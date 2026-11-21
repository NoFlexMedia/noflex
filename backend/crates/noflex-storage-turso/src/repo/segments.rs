// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{EditionId, MediaFileId, Segment, SegmentSource, WorkId};
use noflex_storage::{
    domain::{AudioPrints, Edition, EpisodeAudioPrints, VideoScan},
    error::{StorageError, StorageResult},
    query::{Page, PageCursor},
};
use turso::{Connection, Value};

use crate::{
    convert::{blob_to_uuid, col_blob, col_int, col_text, dt_to_text, text_to_dt, uuid_to_blob},
    error::{backend_msg, map_turso},
    repo::{editions::row_to_edition, search::parse_missing_cursor},
};

// The printf mirrors `noflex_storage::canonical::media_source_fingerprint`, as
// trickplay's does.
const CURRENT: &str = "p.source_fingerprint = printf('%s\n%d\n%s', m.path, m.size_bytes, m.mtime)";

// An edition's first part: its lowest part index, then id.
const FIRST_PART: &str = "m.id = (SELECT pm.id FROM media_files pm WHERE pm.edition_id = e.id \
    ORDER BY pm.part_index ASC, pm.id ASC LIMIT 1)";

const PRINT_COLUMNS: &str = "p.media_file_id, p.source_fingerprint, p.head, p.tail, p.tail_start_ms, p.runtime_ms, p.printed_at";

fn edition_blob(edition: EditionId) -> Value {
    Value::Blob(uuid_to_blob(edition.into_uuid()))
}

pub(crate) async fn for_edition(
    conn: &Connection,
    edition: EditionId,
) -> StorageResult<Vec<Segment>> {
    let mut rows = conn
        .query(
            "SELECT kind, source, start_ms, end_ms FROM edition_segments WHERE edition_id = ?1 \
             ORDER BY start_ms, kind, source",
            vec![edition_blob(edition)],
        )
        .await
        .map_err(map_turso)?;
    let mut segments = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        segments.push(Segment {
            kind: col_text(&row.get_value(0).map_err(map_turso)?)?
                .parse()
                .map_err(backend_msg)?,
            source: col_text(&row.get_value(1).map_err(map_turso)?)?
                .parse()
                .map_err(backend_msg)?,
            start_ms: col_int(&row.get_value(2).map_err(map_turso)?)?,
            end_ms: col_int(&row.get_value(3).map_err(map_turso)?)?,
        });
    }
    Ok(segments)
}

/// Rejects what [`replace`] mustn't store, before its transaction starts.
pub(crate) fn validate(source: SegmentSource, segments: &[Segment]) -> StorageResult<()> {
    for (i, segment) in segments.iter().enumerate() {
        if segment.source != source {
            return Err(StorageError::InvalidInput(format!(
                "a {} segment can't be replaced as {}",
                segment.source.as_str(),
                source.as_str()
            )));
        }
        let none_marker = segment.start_ms == 0 && segment.end_ms == 0;
        if !none_marker && (segment.end_ms <= segment.start_ms || segment.start_ms < 0) {
            return Err(StorageError::InvalidInput(format!(
                "segment {}–{} ms is empty or negative",
                segment.start_ms, segment.end_ms
            )));
        }
        let alone = |s: &&Segment| s.kind == segment.kind && (none_marker || s.end_ms == 0);
        if segments[..i].iter().any(|s| alone(&s)) {
            return Err(StorageError::InvalidInput(format!(
                "an edition can't have no {} and some",
                segment.kind.as_str()
            )));
        }
        let overlaps = |s: &&Segment| {
            s.kind == segment.kind && s.start_ms < segment.end_ms && segment.start_ms < s.end_ms
        };
        if segments[..i].iter().any(|s| overlaps(&s)) {
            return Err(StorageError::InvalidInput(format!(
                "two {} segments from one source overlap",
                segment.kind.as_str()
            )));
        }
    }
    Ok(())
}

pub(crate) async fn replace(
    conn: &Connection,
    edition: EditionId,
    source: SegmentSource,
    segments: &[Segment],
) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM edition_segments WHERE edition_id = ?1 AND source = ?2",
        vec![edition_blob(edition), Value::Text(source.as_str().into())],
    )
    .await
    .map_err(map_turso)?;
    for segment in segments {
        conn.execute(
            "INSERT INTO edition_segments (edition_id, kind, source, start_ms, end_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            vec![
                edition_blob(edition),
                Value::Text(segment.kind.as_str().into()),
                Value::Text(source.as_str().into()),
                Value::Integer(segment.start_ms),
                Value::Integer(segment.end_ms),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

pub(crate) async fn upsert_prints(conn: &Connection, prints: &AudioPrints) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO audio_prints (media_file_id, source_fingerprint, head, tail, tail_start_ms, \
         runtime_ms, printed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT(media_file_id) DO UPDATE SET source_fingerprint = excluded.source_fingerprint, \
         head = excluded.head, tail = excluded.tail, tail_start_ms = excluded.tail_start_ms, \
         runtime_ms = excluded.runtime_ms, printed_at = excluded.printed_at",
        vec![
            Value::Blob(uuid_to_blob(prints.media_file_id.into_uuid())),
            Value::Text(prints.source_fingerprint.clone()),
            Value::Blob(prints.head.clone()),
            Value::Blob(prints.tail.clone()),
            Value::Integer(prints.tail_start_ms),
            Value::Integer(prints.runtime_ms),
            Value::Text(dt_to_text(prints.printed_at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn delete_prints(conn: &Connection, edition: EditionId) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM audio_prints WHERE media_file_id IN \
         (SELECT id FROM media_files WHERE edition_id = ?1)",
        vec![edition_blob(edition)],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn missing_prints(
    conn: &Connection,
    limit: u32,
    cursor: Option<&PageCursor>,
) -> StorageResult<Page<Edition>> {
    missing(conn, "audio_prints", "'episode'", limit, cursor).await
}

pub(crate) async fn upsert_scan(conn: &Connection, scan: &VideoScan) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO video_scans (media_file_id, source_fingerprint, scanned_at) \
         VALUES (?1, ?2, ?3) ON CONFLICT(media_file_id) DO UPDATE SET \
         source_fingerprint = excluded.source_fingerprint, scanned_at = excluded.scanned_at",
        vec![
            Value::Blob(uuid_to_blob(scan.media_file_id.into_uuid())),
            Value::Text(scan.source_fingerprint.clone()),
            Value::Text(dt_to_text(scan.scanned_at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn delete_scans(conn: &Connection, edition: EditionId) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM video_scans WHERE media_file_id IN \
         (SELECT id FROM media_files WHERE edition_id = ?1)",
        vec![edition_blob(edition)],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn missing_scans(
    conn: &Connection,
    limit: u32,
    cursor: Option<&PageCursor>,
) -> StorageResult<Page<Edition>> {
    missing(conn, "video_scans", "'movie', 'episode'", limit, cursor).await
}

/// Editions of works of `kinds` whose first part has no current row in
/// `table`, keyed by `media_file_id` with a `source_fingerprint`.
async fn missing(
    conn: &Connection,
    table: &str,
    kinds: &str,
    limit: u32,
    cursor: Option<&PageCursor>,
) -> StorageResult<Page<Edition>> {
    let mut sql = format!(
        "SELECT e.id, e.work_id, e.name, e.runtime_ms, e.chapters_json \
         FROM editions e JOIN works w ON w.id = e.work_id AND w.kind IN ({kinds}) \
         JOIN media_files m ON {FIRST_PART} \
         LEFT JOIN {table} p ON p.media_file_id = m.id \
         WHERE (p.media_file_id IS NULL OR NOT ({CURRENT}))"
    );
    let mut params = Vec::new();
    if let Some(cursor) = cursor {
        params.push(Value::Blob(parse_missing_cursor(cursor, table)?));
        sql.push_str(" AND e.id > ?1");
    }
    let limit = limit.max(1) as usize;
    sql.push_str(&format!(" ORDER BY e.id ASC LIMIT {}", limit + 1));
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut items = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        items.push(row_to_edition(&row)?);
    }
    let next_cursor = if items.len() > limit {
        items.pop();
        items
            .last()
            .map(|e| PageCursor(e.id.into_uuid().simple().to_string()))
    } else {
        None
    };
    Ok(Page { items, next_cursor })
}

pub(crate) async fn for_series(
    conn: &Connection,
    series: WorkId,
) -> StorageResult<Vec<EpisodeAudioPrints>> {
    let sql = format!(
        "SELECT e.id, w.parent_index, w.index_number, {PRINT_COLUMNS} \
         FROM works season \
         JOIN works w ON w.parent_id = season.id AND w.kind = 'episode' \
         JOIN editions e ON e.work_id = w.id \
         JOIN media_files m ON {FIRST_PART} \
         JOIN audio_prints p ON p.media_file_id = m.id \
         WHERE season.parent_id = ?1 AND {CURRENT} \
         ORDER BY w.parent_index, w.index_number, e.id"
    );
    let mut rows = conn
        .query(&sql, vec![Value::Blob(uuid_to_blob(series.into_uuid()))])
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let int = |i| -> StorageResult<i64> { col_int(&row.get_value(i).map_err(map_turso)?) };
        let int_or_zero = |i| -> StorageResult<i32> {
            let value = row.get_value(i).map_err(map_turso)?;
            Ok(match value {
                Value::Null => 0,
                v => col_int(&v)? as i32,
            })
        };
        let blob = |i| -> StorageResult<Vec<u8>> {
            Ok(col_blob(&row.get_value(i).map_err(map_turso)?)?.to_vec())
        };
        out.push(EpisodeAudioPrints {
            edition_id: EditionId::from_uuid(blob_to_uuid(&blob(0)?)?),
            season: int_or_zero(1)?,
            episode: int_or_zero(2)?,
            prints: AudioPrints {
                media_file_id: MediaFileId::from_uuid(blob_to_uuid(&blob(3)?)?),
                source_fingerprint: col_text(&row.get_value(4).map_err(map_turso)?)?.to_string(),
                head: blob(5)?,
                tail: blob(6)?,
                tail_start_ms: int(7)?,
                runtime_ms: int(8)?,
                printed_at: text_to_dt(col_text(&row.get_value(9).map_err(map_turso)?)?)?,
            },
        });
    }
    Ok(out)
}
