// SPDX-License-Identifier: AGPL-3.0-only
//
// Music waveforms: `media_waveforms` keeps each track file's amplitude along
// its length, for the bytes it was read from.

use noflex_core::{MediaFileId, WorkId};
use noflex_storage::{
    StorageResult,
    waveform::{MediaWaveform, Waveform, WaveformCandidate},
};
use time::OffsetDateTime;
use turso::{Connection, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_blob_opt, col_int, col_int_opt, col_text, dt_to_text,
        text_to_dt, uuid_to_blob,
    },
    error::map_turso,
    repo::media_files::row_to_mf,
};

/// Tracks read at a time while looking for files to read.
const SCAN_PAGE: u32 = 500;

/// A kept waveform counts only for the bytes it was read from.
const CURRENT: &str = "v.size_bytes = m.size_bytes AND v.mtime = m.mtime";

fn work_id(value: &Value) -> StorageResult<WorkId> {
    Ok(WorkId::from_uuid(blob_to_uuid(col_blob(value)?)?))
}

/// Every file without a current waveform of each track after `after`, in
/// track id order, until at least `limit` are found: a track's files are
/// never split across pages, so a caller carrying on after the last
/// candidate's track misses none.
pub(crate) async fn missing(
    conn: &Connection,
    unreadable_since: OffsetDateTime,
    after: Option<WorkId>,
    limit: u32,
) -> StorageResult<Vec<WaveformCandidate>> {
    let mut found = Vec::new();
    // An empty blob sorts before every id.
    let mut cursor = after.map_or_else(Vec::new, |after| uuid_to_blob(after.into_uuid()));
    let since = dt_to_text(unreadable_since)?;
    while (found.len() as u32) < limit {
        let mut rows = conn
            .query(
                "SELECT work_id FROM music_tracks WHERE work_id > ?1 ORDER BY work_id LIMIT ?2",
                vec![Value::Blob(cursor.clone()), i64::from(SCAN_PAGE).into()],
            )
            .await
            .map_err(map_turso)?;
        let mut works = Vec::new();
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            works.push(work_id(&row.get_value(0).map_err(map_turso)?)?);
        }
        drop(rows);
        let Some(last) = works.last() else {
            break;
        };
        cursor = uuid_to_blob(last.into_uuid());
        let placeholders = (2..2 + works.len())
            .map(|n| format!("?{n}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut args: Vec<Value> = vec![since.clone().into()];
        args.extend(
            works
                .iter()
                .map(|work| Value::Blob(uuid_to_blob(work.into_uuid()))),
        );
        let sql = format!(
            "SELECT m.id, m.edition_id, m.path, m.part_index, m.size_bytes, m.mtime, \
                    m.container, m.probe_json, m.subtitle_tracks_json, e.work_id \
             FROM editions e JOIN media_files m ON m.edition_id = e.id \
             WHERE e.work_id IN ({placeholders}) \
               AND NOT EXISTS (SELECT 1 FROM media_waveforms v WHERE v.file_id = m.id \
                    AND {CURRENT} AND (v.peaks IS NOT NULL OR v.measured_at >= ?1))"
        );
        let mut rows = conn.query(&sql, args).await.map_err(map_turso)?;
        let mut page = Vec::new();
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            page.push(WaveformCandidate {
                work: work_id(&row.get_value(9).map_err(map_turso)?)?,
                file: row_to_mf(&row)?,
            });
        }
        drop(rows);
        page.sort_by_key(|candidate| {
            (
                candidate.work.into_uuid(),
                candidate.file.edition_id.into_uuid(),
                candidate.file.part_index,
                candidate.file.id.into_uuid(),
            )
        });
        // Whole tracks only: once `limit` is reached, the next track waits
        // for the next call.
        for candidate in page {
            if (found.len() as u32) >= limit
                && found
                    .last()
                    .is_none_or(|last: &WaveformCandidate| last.work != candidate.work)
            {
                return Ok(found);
            }
            found.push(candidate);
        }
    }
    Ok(found)
}

/// Keep `kept` if its file still has the bytes it was read from. Serial: the
/// row references the file.
pub(crate) async fn keep(conn: &Connection, kept: &MediaWaveform) -> StorageResult<bool> {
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
    let (peaks, rms, duration) = match &kept.value {
        Some(waveform) => (
            Value::Blob(waveform.peaks.clone()),
            Value::Blob(waveform.rms.clone()),
            Value::Integer(i64::try_from(waveform.duration_ms).unwrap_or(i64::MAX)),
        ),
        None => (Value::Null, Value::Null, Value::Null),
    };
    conn.execute(
        "INSERT INTO media_waveforms \
            (file_id, size_bytes, mtime, peaks, rms, duration_ms, measured_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT (file_id) DO UPDATE SET size_bytes = excluded.size_bytes, \
            mtime = excluded.mtime, peaks = excluded.peaks, rms = excluded.rms, \
            duration_ms = excluded.duration_ms, measured_at = excluded.measured_at",
        turso::params![
            file,
            size,
            mtime,
            peaks,
            rms,
            duration,
            dt_to_text(kept.measured_at)?
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(true)
}

/// `file`'s kept waveform, if it's of the bytes the file has now.
pub(crate) async fn get(
    conn: &Connection,
    file: MediaFileId,
) -> StorageResult<Option<MediaWaveform>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT v.size_bytes, v.mtime, v.peaks, v.rms, v.duration_ms, v.measured_at \
                 FROM media_waveforms v JOIN media_files m ON m.id = v.file_id \
                 WHERE v.file_id = ?1 AND {CURRENT}"
            ),
            [uuid_to_blob(file.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let value = |i| row.get_value(i).map_err(map_turso);
    let waveform = match (
        col_blob_opt(&value(2)?)?,
        col_blob_opt(&value(3)?)?,
        col_int_opt(&value(4)?)?,
    ) {
        (Some(peaks), Some(rms), Some(duration)) => Some(Waveform {
            peaks,
            rms,
            duration_ms: u64::try_from(duration).unwrap_or_default(),
        }),
        _ => None,
    };
    Ok(Some(MediaWaveform {
        file,
        size_bytes: u64::try_from(col_int(&value(0)?)?).unwrap_or_default(),
        mtime: text_to_dt(col_text(&value(1)?)?)?,
        value: waveform,
        measured_at: text_to_dt(col_text(&value(5)?)?)?,
    }))
}
