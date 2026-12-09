// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{LibraryId, MediaFileId, WorkId};
use noflex_storage::{
    StorageResult,
    loudness::{AlbumLoudness, LoudnessCandidate, MediaLoudness},
    plugin_analysis::{AnalysisJobId, Loudness},
};
use time::OffsetDateTime;
use turso::{Connection, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_text, col_text_opt, dt_to_text, parse_json,
        text_to_dt, to_json, uuid_to_blob,
    },
    error::map_turso,
    repo::media_files::row_to_mf,
};

/// A kept measurement counts only for the bytes it was taken from.
const CURRENT: &str = "l.size_bytes = m.size_bytes AND l.mtime = m.mtime";

/// A page of track files in `libraries` without a current measurement by
/// the `(provider, model)`, in id order after `after`.
pub(crate) async fn missing(
    conn: &Connection,
    libraries: &[LibraryId],
    (provider, model): (&str, &str),
    unmeasurable_since: OffsetDateTime,
    after: Option<MediaFileId>,
    limit: u32,
) -> StorageResult<Vec<LoudnessCandidate>> {
    if libraries.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let mut args: Vec<Value> = vec![
        provider.into(),
        model.into(),
        i64::from(limit).into(),
        after
            .map_or_else(Vec::new, |after| uuid_to_blob(after.into_uuid()))
            .into(),
        dt_to_text(unmeasurable_since)?.into(),
    ];
    let first = args.len() + 1;
    let libraries_in = (first..first + libraries.len())
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(",");
    args.extend(
        libraries
            .iter()
            .map(|id| Value::Blob(uuid_to_blob(id.into_uuid()))),
    );
    // An empty blob sorts before every id.
    let sql = format!(
        "SELECT m.id, m.edition_id, m.path, m.part_index, m.size_bytes, m.mtime, m.container, \
                m.probe_json, m.subtitle_tracks_json, w.library_id, w.id \
         FROM media_files m \
         JOIN editions e ON e.id = m.edition_id \
         JOIN works w ON w.id = e.work_id \
         WHERE m.id > ?4 AND w.kind = 'track' AND w.library_id IN ({libraries_in}) \
           AND NOT EXISTS (SELECT 1 FROM media_loudness l WHERE l.file_id = m.id \
                AND {CURRENT} AND l.provider = ?1 AND l.model = ?2 \
                AND (l.value_json IS NOT NULL OR l.measured_at >= ?5)) \
         ORDER BY m.id LIMIT ?3"
    );
    let mut rows = conn.query(&sql, args).await.map_err(map_turso)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let library = row.get_value(9).map_err(map_turso)?;
        let work = row.get_value(10).map_err(map_turso)?;
        found.push(LoudnessCandidate {
            library: LibraryId::from_uuid(blob_to_uuid(col_blob(&library)?)?),
            work: WorkId::from_uuid(blob_to_uuid(col_blob(&work)?)?),
            file: row_to_mf(&row)?,
        });
    }
    Ok(found)
}

/// Keep `kept` if its file still has the bytes it was measured from, and
/// drop the job it came from either way. Serial: the row references the file.
pub(crate) async fn keep(
    conn: &Connection,
    kept: &MediaLoudness,
    job: Option<AnalysisJobId>,
) -> StorageResult<bool> {
    if let Some(job) = job {
        conn.execute(
            "DELETE FROM plugin_analysis_jobs WHERE id = ?1",
            [uuid_to_blob(job.0)],
        )
        .await
        .map_err(map_turso)?;
    }
    let file = uuid_to_blob(kept.file.into_uuid());
    let size = i64::try_from(kept.size_bytes).unwrap_or(i64::MAX);
    let mtime = dt_to_text(kept.mtime)?;
    let mut rows = conn
        .query(
            "SELECT 1 FROM media_files WHERE id = ?1 AND size_bytes = ?2 AND mtime = ?3",
            (file.clone(), size, mtime.clone()),
        )
        .await
        .map_err(map_turso)?;
    if rows.next().await.map_err(map_turso)?.is_none() {
        return Ok(false);
    }
    drop(rows);
    let value = kept.value.as_ref().map(to_json).transpose()?;
    conn.execute(
        "INSERT INTO media_loudness \
            (file_id, size_bytes, mtime, provider, model, value_json, measured_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT (file_id) DO UPDATE SET size_bytes = excluded.size_bytes, \
            mtime = excluded.mtime, provider = excluded.provider, model = excluded.model, \
            value_json = excluded.value_json, measured_at = excluded.measured_at",
        turso::params![
            file,
            size,
            mtime,
            kept.provider.as_str(),
            kept.model.as_str(),
            value.map_or(Value::Null, Value::Text),
            dt_to_text(kept.measured_at)?
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(true)
}

/// `file`'s kept measurement, if it's of the bytes the file has now.
pub(crate) async fn get(
    conn: &Connection,
    file: MediaFileId,
) -> StorageResult<Option<MediaLoudness>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT l.size_bytes, l.mtime, l.provider, l.model, l.value_json, l.measured_at \
                 FROM media_loudness l JOIN media_files m ON m.id = l.file_id \
                 WHERE l.file_id = ?1 AND {CURRENT}"
            ),
            [uuid_to_blob(file.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let value = |i| row.get_value(i).map_err(map_turso);
    Ok(Some(MediaLoudness {
        file,
        size_bytes: u64::try_from(col_int(&value(0)?)?).unwrap_or_default(),
        mtime: text_to_dt(col_text(&value(1)?)?)?,
        provider: col_text(&value(2)?)?.to_owned(),
        model: col_text(&value(3)?)?.to_owned(),
        value: col_text_opt(&value(4)?)?
            .map(|json| parse_json(&json))
            .transpose()?,
        measured_at: text_to_dt(col_text(&value(5)?)?)?,
    }))
}

/// The album `file`'s track is on: one current measurement per track, from
/// its first file by id that has one. A track whose every file was found
/// unmeasurable counts as neither pending nor measured.
pub(crate) async fn album(
    conn: &Connection,
    file: MediaFileId,
) -> StorageResult<Option<AlbumLoudness>> {
    let mut rows = conn
        .query(
            "SELECT p.id FROM media_files m \
             JOIN editions e ON e.id = m.edition_id \
             JOIN works w ON w.id = e.work_id \
             JOIN works p ON p.id = w.parent_id \
             WHERE m.id = ?1 AND w.kind = 'track' AND p.kind = 'album'",
            [uuid_to_blob(file.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let album = col_blob(&row.get_value(0).map_err(map_turso)?)?.to_vec();
    drop(rows);
    let mut rows = conn
        .query(
            &format!(
                "SELECT t.id, CASE WHEN {CURRENT} THEN 1 ELSE 0 END, l.value_json \
                 FROM works t \
                 LEFT JOIN editions e ON e.work_id = t.id \
                 LEFT JOIN media_files m ON m.edition_id = e.id \
                 LEFT JOIN media_loudness l ON l.file_id = m.id \
                 WHERE t.parent_id = ?1 AND t.kind = 'track' \
                 ORDER BY t.id, m.id"
            ),
            [album],
        )
        .await
        .map_err(map_turso)?;
    /// One track's files, as read so far.
    struct Track {
        id: Vec<u8>,
        measured: Option<Loudness>,
        /// It has no file, or a file not measured as it is now.
        waiting: bool,
    }
    fn close(track: Track, out: &mut AlbumLoudness) {
        match track.measured {
            Some(loudness) => out.measured.push(loudness),
            None if track.waiting => out.pending += 1,
            None => {}
        }
    }
    let mut out = AlbumLoudness::default();
    let mut track: Option<Track> = None;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let id = col_blob(&row.get_value(0).map_err(map_turso)?)?.to_vec();
        let current = match track.take() {
            Some(current) if current.id == id => current,
            done => {
                if let Some(done) = done {
                    close(done, &mut out);
                }
                Track {
                    id,
                    measured: None,
                    waiting: false,
                }
            }
        };
        let current = track.insert(current);
        let fresh = matches!(row.get_value(1).map_err(map_turso)?, Value::Integer(1));
        match col_text_opt(&row.get_value(2).map_err(map_turso)?)? {
            Some(json) if fresh && current.measured.is_none() => {
                current.measured = Some(parse_json(&json)?);
            }
            // Found unmeasurable, or a second measured file.
            _ if fresh => {}
            // No file at all, or one not measured as it is now.
            _ => current.waiting = true,
        }
    }
    if let Some(done) = track {
        close(done, &mut out);
    }
    Ok(Some(out))
}
