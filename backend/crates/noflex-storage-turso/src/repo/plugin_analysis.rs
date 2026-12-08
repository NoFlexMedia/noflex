// SPDX-License-Identifier: AGPL-3.0-only

use noflex_storage::{
    StorageError, StorageResult,
    canonical::media_source_fingerprint,
    plugin_analysis::{AnalysisJob, AnalysisJobId, AnalysisRevision, AnalysisState},
};
use time::{Duration, OffsetDateTime};
use turso::{Connection, Row};

use crate::{
    convert::{dt_to_text, text_to_dt, uuid_to_blob},
    error::{backend, map_turso},
};

// Quotas count unexpired queued jobs only: a finished job costs the worker
// nothing, and counting it would lock its owner out for its retention.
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

/// Write `job` at a freshly minted revision if the stored one is still
/// `expected`. Without `verify_scan`, only a schedule change of an existing
/// job passes. Uses the serial lane for the source, association, user
/// access, and quota checks.
pub(crate) async fn put(
    conn: &Connection,
    job: &AnalysisJob,
    expected: Option<AnalysisRevision>,
    verify_scan: bool,
) -> StorageResult<Option<AnalysisRevision>> {
    let now = OffsetDateTime::now_utc();
    let cutoff = dt_to_text(now)?;
    let previous = load(conn, job.id, &cutoff).await?;
    if previous.as_ref().map(|(job, _)| job.revision) != expected {
        return Ok(None);
    }
    if let Some((old, _)) = &previous {
        if old.target != job.target
            || old.owner != job.owner
            || old.provider != job.provider
            || old.contract != job.contract
            || old.version != job.version
        {
            return Ok(None);
        }
        // Ending a queued job publishes nothing, so it needs no source check,
        // which a job given up on because its source went away would fail.
        if !verify_scan
            && (old.input != job.input
                || (old.state != job.state
                    && !matches!(
                        (&old.state, &job.state),
                        (
                            AnalysisState::Queued { .. },
                            AnalysisState::Cancelled | AnalysisState::Failed
                        )
                    )))
        {
            return Ok(None);
        }
    }
    if (verify_scan || expected.is_none()) && !current(conn, job).await? {
        return Ok(None);
    }
    let revision = AnalysisRevision::new();
    let job = &AnalysisJob {
        revision,
        ..job.clone()
    };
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
    let due = (!matches!(job.state, AnalysisState::Cancelled))
        .then(|| dt_to_text(job.due_at))
        .transpose()?;
    let queued = matches!(job.state, AnalysisState::Queued { .. });
    let enters_queue = queued
        && previous
            .as_ref()
            .is_none_or(|(old, _)| !matches!(old.state, AnalysisState::Queued { .. }));
    if enters_queue && full(conn, job, &cutoff).await? {
        return Err(StorageError::Constraint(
            "analysis job capacity reached".into(),
        ));
    }
    let changed = if let Some(expected) = expected {
        conn.execute(
            "UPDATE plugin_analysis_jobs SET revision = ?2, due_at = ?3, state_json = ?4, \
             expires_at = ?5, queued = ?6 WHERE id = ?1 AND revision = ?7",
            turso::params![
                id,
                uuid_to_blob(revision.0),
                due,
                json,
                expires,
                i64::from(queued),
                uuid_to_blob(expected.0)
            ],
        )
        .await
    } else {
        conn.execute(
            "DELETE FROM plugin_analysis_jobs WHERE id = ?1 AND expires_at <= ?2",
            (id.as_slice(), cutoff),
        )
        .await
        .map_err(map_turso)?;
        conn.execute(
            "INSERT INTO plugin_analysis_jobs \
             (id, revision, due_at, expires_at, state_json, queued, user_id, caller, file_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT (id) DO NOTHING",
            turso::params![
                id,
                uuid_to_blob(revision.0),
                due,
                expires,
                json,
                i64::from(queued),
                job.owner.user.map(|id| uuid_to_blob(id.into_uuid())),
                job.owner.caller.as_str(),
                uuid_to_blob(job.target.file.into_uuid()),
            ],
        )
        .await
    }
    .map_err(map_turso)?;
    Ok((changed == 1).then_some(revision))
}

/// Whether queueing `job` would pass the server's cap or its owner's: a
/// user's across every caller, or a service caller's own.
async fn full(conn: &Connection, job: &AnalysisJob, now: &str) -> StorageResult<bool> {
    const LIVE: &str = "queued = 1 AND expires_at > ?1";
    let (owner, owner_args, limit) = match job.owner.user {
        Some(user) => (
            "user_id = ?3",
            turso::Value::Blob(uuid_to_blob(user.into_uuid())),
            MAX_USER_JOBS,
        ),
        None => (
            "user_id IS NULL AND caller = ?3",
            turso::Value::Text(job.owner.caller.clone()),
            MAX_SERVICE_JOBS,
        ),
    };
    let mut rows = conn
        .query(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM plugin_analysis_jobs WHERE {LIVE} LIMIT 1 OFFSET ?2) \
                 OR EXISTS(SELECT 1 FROM plugin_analysis_jobs WHERE {owner} AND {LIVE} \
                    LIMIT 1 OFFSET ?4)"
            ),
            turso::params![now, MAX_JOBS - 1, owner_args, limit - 1],
        )
        .await
        .map_err(map_turso)?;
    let full = rows
        .next()
        .await
        .map_err(map_turso)?
        .map(|row| row.get::<i64>(0))
        .transpose()
        .map_err(map_turso)?;
    Ok(full != Some(0))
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

#[cfg(test)]
mod tests {
    use noflex_core::{EditionId, MediaFileId, MetadataStatus, UserId, WorkId, WorkKind};
    use noflex_storage::{
        Storage,
        domain::{Edition, Library, MediaFile, Work},
        plugin_analysis::{
            AnalysisInput, AnalysisOwner, AnalysisSourceKind, AnalysisTarget, AnalysisValue,
        },
    };
    use uuid::Uuid;

    use super::*;
    use crate::{TursoStore, transaction};

    #[tokio::test]
    async fn quotas_count_unexpired_queued_jobs_per_owner() {
        let store = TursoStore::open_temp().await.unwrap();
        store.migrate().await.unwrap();
        let now = OffsetDateTime::now_utc() - Duration::seconds(1);
        let library = Library::default();
        let work = Work {
            id: WorkId::new(),
            kind: WorkKind::Movie,
            parent_id: None,
            library_id: library.id,
            title: "Quota".into(),
            sort_title: "quota".into(),
            year: None,
            release_date: None,
            overview: None,
            external_ids: vec![],
            index_number: None,
            index_end: None,
            parent_index: None,
            metadata_status: MetadataStatus::Unconfirmed,
            tagline: None,
            original_title: None,
            community_rating: None,
            locked_fields: vec![],
            metadata_provider: None,
            scan_key: None,
            added_at: now,
            updated_at: now,
        };
        let edition = Edition {
            chapters_source: Default::default(),
            id: EditionId::new(),
            work_id: work.id,
            name: "Default".into(),
            runtime_ms: None,
            chapters: vec![],
        };
        let file = MediaFile {
            id: MediaFileId::new(),
            edition_id: edition.id,
            path: "/srv/analysis-quota.mkv".into(),
            part_index: 0,
            size_bytes: 1024,
            mtime: now,
            container: None,
            probe: serde_json::json!({}).into(),
            subtitle_tracks: Vec::new(),
        };
        store.upsert_library(&library).await.unwrap();
        store.upsert_work(&work).await.unwrap();
        store.upsert_edition(&edition).await.unwrap();
        store.upsert_media_file(&file).await.unwrap();
        let job = |user: Option<UserId>, caller: &str| AnalysisJob {
            id: AnalysisJobId(Uuid::now_v7()),
            revision: AnalysisRevision::default(),
            owner: AnalysisOwner {
                user,
                caller: caller.into(),
            },
            target: AnalysisTarget {
                work: work.id,
                edition: edition.id,
                file: file.id,
                track: None,
                interval: None,
            },
            provider: "levels".into(),
            contract: "noflex/loudness".into(),
            version: 0,
            input: AnalysisInput {
                library: library.id,
                scan: media_source_fingerprint(&file.path, file.size_bytes, file.mtime),
                revision: String::new(),
                implementation: String::new(),
                model: String::new(),
                source: AnalysisSourceKind::Audio,
                track: None,
                track_index: None,
                interval: None,
            },
            state: AnalysisState::Queued {
                through_ms: 0,
                checkpoint: Vec::new(),
            },
            due_at: now,
            attempts: 0,
        };

        let mut jobs = Vec::new();
        for _ in 0..MAX_SERVICE_JOBS {
            let queued = job(None, "busy");
            let revision = store.put_analysis_job(&queued, None).await.unwrap();
            jobs.push((queued, revision.expect("queued")));
        }
        let over = job(None, "busy");
        assert!(store.put_analysis_job(&over, None).await.is_err());
        assert!(
            store
                .put_analysis_job(&job(None, "other"), None)
                .await
                .unwrap()
                .is_some(),
            "another caller has its own quota"
        );

        let (mut done, revision) = jobs.pop().unwrap();
        done.state = AnalysisState::Complete(AnalysisValue::Opaque(Vec::new()));
        assert!(
            store
                .put_analysis_job(&done, Some(revision))
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            store.put_analysis_job(&over, None).await.unwrap().is_some(),
            "a finished job frees its slot"
        );

        let (expired, _) = jobs.pop().unwrap();
        let tx = transaction::begin(&store.writers, &store.gates, transaction::Lane::Serial)
            .await
            .unwrap();
        tx.connection()
            .execute(
                "UPDATE plugin_analysis_jobs SET expires_at = ?2 WHERE id = ?1",
                (uuid_to_blob(expired.id.0), dt_to_text(now).unwrap()),
            )
            .await
            .unwrap();
        tx.finish(Ok(())).await.unwrap();
        assert!(
            store
                .put_analysis_job(&job(None, "busy"), None)
                .await
                .unwrap()
                .is_some(),
            "an expired job frees its slot before it's pruned"
        );
    }
}
