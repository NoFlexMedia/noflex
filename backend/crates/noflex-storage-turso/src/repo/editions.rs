// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashMap;

use noflex_core::{EditionId, WorkId};
use noflex_storage::{
    domain::{Chapter, ChaptersSource, Edition, EditionBook},
    error::StorageResult,
};
use turso::{Connection, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_int_opt, col_text, col_text_opt, parse_json, to_json,
        uuid_to_blob,
    },
    error::{backend_msg, map_turso},
};

const UPSERT: &str = "INSERT INTO editions (\
    id, work_id, name, runtime_ms, chapters_json, chapters_source\
) VALUES (?1,?2,?3,?4,?5,?6) \
ON CONFLICT(work_id, name) DO UPDATE SET \
    work_id = excluded.work_id, \
    name = excluded.name, \
    runtime_ms = excluded.runtime_ms, \
    chapters_json = excluded.chapters_json, \
    chapters_source = excluded.chapters_source \
RETURNING id";

// Same parameter layout as UPSERT. Run first so an existing id keeps its
// identity across a rename or re-parent instead of colliding on the PK.
const UPDATE_BY_ID: &str = "UPDATE editions SET \
    work_id = ?2, \
    name = ?3, \
    runtime_ms = ?4, \
    chapters_json = ?5, \
    chapters_source = ?6 \
WHERE id = ?1";

const FOR_WORK: &str = "SELECT id, work_id, name, runtime_ms, chapters_json, chapters_source \
    FROM editions WHERE work_id = ?1 ORDER BY name";

const GET: &str = "SELECT id, work_id, name, runtime_ms, chapters_json, chapters_source \
    FROM editions WHERE id = ?1";

const BOOK: &str = "SELECT subtitle, edition_title, publisher, imprint, language, \
    release_date, page_count, abridged, dramatized, isbn, asin, format \
    FROM edition_books WHERE edition_id = ?1";

const SET_BOOK: &str = "INSERT INTO edition_books (\
    edition_id, subtitle, edition_title, publisher, imprint, language, \
    release_date, page_count, abridged, dramatized, isbn, asin, format\
) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13) \
ON CONFLICT(edition_id) DO UPDATE SET \
    subtitle = excluded.subtitle, \
    edition_title = excluded.edition_title, \
    publisher = excluded.publisher, \
    imprint = excluded.imprint, \
    language = excluded.language, \
    release_date = excluded.release_date, \
    page_count = excluded.page_count, \
    abridged = excluded.abridged, \
    dramatized = excluded.dramatized, \
    isbn = excluded.isbn, \
    asin = excluded.asin, \
    format = excluded.format";

const DELETE: &str = "DELETE FROM editions WHERE id = ?1";

pub(crate) async fn upsert(conn: &Connection, ed: &Edition) -> StorageResult<EditionId> {
    let params: Vec<Value> = vec![
        Value::Blob(uuid_to_blob(ed.id.into_uuid())),
        Value::Blob(uuid_to_blob(ed.work_id.into_uuid())),
        Value::Text(ed.name.clone()),
        ed.runtime_ms.map(Value::Integer).unwrap_or(Value::Null),
        Value::Text(to_json(&ed.chapters)?),
        Value::Text(source_text(ed.chapters_source).to_string()),
    ];
    let updated = conn
        .execute(UPDATE_BY_ID, params.clone())
        .await
        .map_err(map_turso)?;
    if updated != 0 {
        return Ok(ed.id);
    }
    let mut rows = conn.query(UPSERT, params).await.map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or_else(|| backend_msg("edition upsert returned no id"))?;
    let id = row.get_value(0).map_err(map_turso)?;
    Ok(EditionId::from_uuid(blob_to_uuid(col_blob(&id)?)?))
}

pub(crate) async fn get(conn: &Connection, id: EditionId) -> StorageResult<Option<Edition>> {
    let mut rows = conn
        .query(GET, vec![Value::Blob(uuid_to_blob(id.into_uuid()))])
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    Ok(Some(row_to_edition(&row)?))
}

pub(crate) async fn get_many(conn: &Connection, ids: &[EditionId]) -> StorageResult<Vec<Edition>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = (1..=ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = GET.replace("id = ?1", &format!("id IN ({placeholders})"));
    let params = ids
        .iter()
        .map(|id| Value::Blob(uuid_to_blob(id.into_uuid())))
        .collect::<Vec<_>>();
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut by_id = HashMap::with_capacity(ids.len());
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let edition = row_to_edition(&row)?;
        by_id.insert(edition.id, edition);
    }
    Ok(ids.iter().filter_map(|id| by_id.get(id).cloned()).collect())
}

pub(crate) async fn for_work(conn: &Connection, work: WorkId) -> StorageResult<Vec<Edition>> {
    let mut rows = conn
        .query(FOR_WORK, vec![Value::Blob(uuid_to_blob(work.into_uuid()))])
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_edition(&row)?);
    }
    Ok(out)
}

/// Reads the runtime of each work's first edition by name, omitting works
/// with no first edition or no runtime on that edition.
pub(crate) async fn work_runtimes(
    conn: &Connection,
    works: &[WorkId],
) -> StorageResult<HashMap<WorkId, i64>> {
    let mut out = HashMap::new();
    for chunk in works.chunks(200) {
        let placeholders = (1..=chunk.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT w.id, (SELECT e.runtime_ms FROM editions e INDEXED BY editions_work_name \
             WHERE e.work_id = w.id ORDER BY e.name LIMIT 1) \
             FROM works w WHERE w.id IN ({placeholders})"
        );
        let params = chunk
            .iter()
            .map(|id| Value::Blob(uuid_to_blob(id.into_uuid())))
            .collect::<Vec<_>>();
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            if let Some(runtime) = col_int_opt(&row.get_value(1).map_err(map_turso)?)? {
                let id = row.get_value(0).map_err(map_turso)?;
                out.insert(WorkId::from_uuid(blob_to_uuid(col_blob(&id)?)?), runtime);
            }
        }
    }
    Ok(out)
}

pub(super) fn row_to_edition(row: &turso::Row) -> StorageResult<Edition> {
    let id = row.get_value(0).map_err(map_turso)?;
    let work_id = row.get_value(1).map_err(map_turso)?;
    let name = row.get_value(2).map_err(map_turso)?;
    let runtime_ms = row.get_value(3).map_err(map_turso)?;
    let chapters_json = row.get_value(4).map_err(map_turso)?;
    let chapters: Vec<Chapter> = parse_json(col_text(&chapters_json)?)?;
    let chapters_source = text_source(col_text(&row.get_value(5).map_err(map_turso)?)?)?;
    Ok(Edition {
        id: EditionId::from_uuid(blob_to_uuid(col_blob(&id)?)?),
        work_id: WorkId::from_uuid(blob_to_uuid(col_blob(&work_id)?)?),
        name: col_text(&name)?.to_string(),
        runtime_ms: col_int_opt(&runtime_ms)?,
        chapters,
        chapters_source,
    })
}

fn source_text(source: ChaptersSource) -> &'static str {
    match source {
        ChaptersSource::File => "file",
        ChaptersSource::Provider => "provider",
        ChaptersSource::Manual => "manual",
    }
}

fn text_source(text: &str) -> StorageResult<ChaptersSource> {
    Ok(match text {
        "file" => ChaptersSource::File,
        "provider" => ChaptersSource::Provider,
        "manual" => ChaptersSource::Manual,
        other => return Err(backend_msg(format!("unknown chapters source {other:?}"))),
    })
}

pub(crate) async fn book(conn: &Connection, id: EditionId) -> StorageResult<Option<EditionBook>> {
    let mut rows = conn
        .query(BOOK, vec![Value::Blob(uuid_to_blob(id.into_uuid()))])
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let text = |i| -> StorageResult<Option<String>> {
        col_text_opt(&row.get_value(i).map_err(map_turso)?)
    };
    let int =
        |i| -> StorageResult<Option<i64>> { col_int_opt(&row.get_value(i).map_err(map_turso)?) };
    Ok(Some(EditionBook {
        subtitle: text(0)?,
        edition_title: text(1)?,
        publisher: text(2)?,
        imprint: text(3)?,
        language: text(4)?,
        release_date: text(5)?,
        page_count: int(6)?.and_then(|n| u32::try_from(n).ok()),
        abridged: int(7)?.map(|n| n != 0),
        dramatized: col_int(&row.get_value(8).map_err(map_turso)?)? != 0,
        isbn: text(9)?,
        asin: text(10)?,
        format: text(11)?,
    }))
}

pub(crate) async fn set_book(
    conn: &Connection,
    id: EditionId,
    book: &EditionBook,
) -> StorageResult<()> {
    let text = |v: &Option<String>| v.clone().map(Value::Text).unwrap_or(Value::Null);
    conn.execute(
        SET_BOOK,
        vec![
            Value::Blob(uuid_to_blob(id.into_uuid())),
            text(&book.subtitle),
            text(&book.edition_title),
            text(&book.publisher),
            text(&book.imprint),
            text(&book.language),
            text(&book.release_date),
            book.page_count
                .map(|n| Value::Integer(i64::from(n)))
                .unwrap_or(Value::Null),
            book.abridged
                .map(|b| Value::Integer(i64::from(b)))
                .unwrap_or(Value::Null),
            Value::Integer(i64::from(book.dramatized)),
            text(&book.isbn),
            text(&book.asin),
            text(&book.format),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn set_chapters(
    conn: &Connection,
    id: EditionId,
    chapters: &[Chapter],
    source: ChaptersSource,
    replacing: &[ChaptersSource],
) -> StorageResult<bool> {
    if replacing.is_empty() {
        return Ok(false);
    }
    let allowed = (0..replacing.len())
        .map(|i| format!("?{}", i + 4))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "UPDATE editions SET chapters_json = ?2, chapters_source = ?3 \
         WHERE id = ?1 AND chapters_source IN ({allowed})"
    );
    let mut params = vec![
        Value::Blob(uuid_to_blob(id.into_uuid())),
        Value::Text(to_json(&chapters)?),
        Value::Text(source_text(source).to_string()),
    ];
    params.extend(
        replacing
            .iter()
            .map(|s| Value::Text(source_text(*s).to_string())),
    );
    let written = conn.execute(&sql, params).await.map_err(map_turso)?;
    Ok(written != 0)
}

pub(crate) async fn delete(conn: &Connection, id: EditionId) -> StorageResult<()> {
    conn.execute(DELETE, vec![Value::Blob(uuid_to_blob(id.into_uuid()))])
        .await
        .map_err(map_turso)?;
    Ok(())
}
