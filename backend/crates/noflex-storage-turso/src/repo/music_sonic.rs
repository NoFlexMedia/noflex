// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's sonic analysis: `music_sonic` records what was heard of each
// track, `embeddings` under target kind `sonic` hold the vectors of tracks,
// albums and artists, and `tag_assignments` sourced `provider:sonic` the
// moods and styles heard.

use std::collections::HashMap;

use noflex_core::{LibraryId, TagId, WorkId};
use noflex_storage::{
    StorageResult,
    domain::{Tag, Work},
    music_sonic::{
        MOOD_TAG_NAMESPACE, SONIC_EMBEDDING_TARGET, SONIC_TAG_SOURCE, STYLE_TAG_NAMESPACE,
        SonicCandidate, SonicRecord, SonicTag, mean_direction,
    },
};
use time::OffsetDateTime;
use turso::{Connection, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_text, col_text_opt, dt_to_text, parse_json,
        text_to_dt, uuid_to_blob,
    },
    error::map_turso,
    repo::{
        media_files::row_to_mf,
        photo_intelligence::{decode, encode},
        tags,
    },
};

/// Tracks read at a time while looking for those to analyse.
const SCAN_PAGE: u32 = 500;

/// A sonic vector that changed, for the in-memory index once committed:
/// `None` when the work lost it.
pub(crate) type Changed = (LibraryId, &'static str, WorkId, Option<Vec<f32>>);

fn blob(work: WorkId) -> Value {
    Value::Blob(uuid_to_blob(work.into_uuid()))
}

fn work_id(value: &Value) -> StorageResult<WorkId> {
    Ok(WorkId::from_uuid(blob_to_uuid(col_blob(value)?)?))
}

/// `?{first}, ?{first + 1}, …` for `count` parameters.
fn placeholders(first: usize, count: usize) -> String {
    (first..first + count)
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// The record kept for a track, as the scan reads it.
struct Kept {
    file: Vec<u8>,
    size_bytes: i64,
    mtime: String,
    model: String,
    heard: bool,
    analysed_at: OffsetDateTime,
}

/// Up to `limit` tracks after `after`, in id order, with no current record
/// by `model`. Reads [`SCAN_PAGE`] tracks at a time until it has `limit`.
pub(crate) async fn missing(
    conn: &Connection,
    model: &str,
    failed_before: OffsetDateTime,
    after: Option<WorkId>,
    limit: u32,
) -> StorageResult<Vec<SonicCandidate>> {
    let mut found = Vec::new();
    // An empty blob sorts before every id.
    let mut cursor = after.map_or_else(Vec::new, |after| uuid_to_blob(after.into_uuid()));
    while (found.len() as u32) < limit {
        let mut rows = conn
            .query(
                "SELECT t.work_id, w.library_id, s.file_id, s.size_bytes, s.mtime, s.model, \
                        s.heard, s.analysed_at \
                 FROM music_tracks t \
                 JOIN works w ON w.id = t.work_id \
                 LEFT JOIN music_sonic s ON s.work_id = t.work_id \
                 WHERE t.work_id > ?1 ORDER BY t.work_id LIMIT ?2",
                vec![Value::Blob(cursor.clone()), i64::from(SCAN_PAGE).into()],
            )
            .await
            .map_err(map_turso)?;
        let mut page: Vec<(WorkId, LibraryId, Option<Kept>)> = Vec::new();
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let get = |i| row.get_value(i).map_err(map_turso);
            let work = work_id(&get(0)?)?;
            let library = LibraryId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?);
            let kept = match get(2)? {
                Value::Blob(file) => Some(Kept {
                    file,
                    size_bytes: col_int(&get(3)?)?,
                    mtime: col_text(&get(4)?)?.to_string(),
                    model: col_text(&get(5)?)?.to_string(),
                    heard: col_int(&get(6)?)? != 0,
                    analysed_at: text_to_dt(col_text(&get(7)?)?)?,
                }),
                _ => None,
            };
            page.push((work, library, kept));
        }
        drop(rows);
        let Some((last, _, _)) = page.last() else {
            break;
        };
        cursor = uuid_to_blob(last.into_uuid());
        let ids: Vec<WorkId> = page.iter().map(|(work, _, _)| *work).collect();
        let files = first_files(conn, &ids).await?;
        for (work, library, kept) in page {
            let Some(file) = files.get(&work) else {
                continue;
            };
            let current = kept.is_some_and(|kept| {
                kept.file == uuid_to_blob(file.id.into_uuid())
                    && kept.size_bytes == i64::try_from(file.size_bytes).unwrap_or(i64::MAX)
                    && dt_to_text(file.mtime).is_ok_and(|mtime| mtime == kept.mtime)
                    && kept.model == model
                    && (kept.heard || kept.analysed_at >= failed_before)
            });
            if !current && (found.len() as u32) < limit {
                found.push(SonicCandidate {
                    library,
                    work,
                    file: file.clone(),
                });
            }
        }
    }
    Ok(found)
}

/// Each of `works`' first file: its first edition's first part, by id.
async fn first_files(
    conn: &Connection,
    works: &[WorkId],
) -> StorageResult<HashMap<WorkId, noflex_storage::domain::MediaFile>> {
    let sql = format!(
        "SELECT m.id, m.edition_id, m.path, m.part_index, m.size_bytes, m.mtime, m.container, \
                m.probe_json, m.subtitle_tracks_json, e.work_id \
         FROM editions e JOIN media_files m ON m.edition_id = e.id \
         WHERE e.work_id IN ({})",
        placeholders(1, works.len())
    );
    let mut rows = conn
        .query(&sql, works.iter().map(|w| blob(*w)).collect::<Vec<_>>())
        .await
        .map_err(map_turso)?;
    let mut first: HashMap<WorkId, noflex_storage::domain::MediaFile> = HashMap::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let work = work_id(&row.get_value(9).map_err(map_turso)?)?;
        let file = row_to_mf(&row)?;
        let earlier = |held: &noflex_storage::domain::MediaFile| {
            (
                file.edition_id.into_uuid(),
                file.part_index,
                file.id.into_uuid(),
            ) < (
                held.edition_id.into_uuid(),
                held.part_index,
                held.id.into_uuid(),
            )
        };
        if first.get(&work).is_none_or(earlier) {
            first.insert(work, file);
        }
    }
    Ok(first)
}

/// Record `record` if its file still has those bytes, returning the track's
/// library and the vector that changed. Serial: it references the file.
pub(crate) async fn record(
    conn: &Connection,
    record: &SonicRecord,
) -> StorageResult<Option<Changed>> {
    let file = uuid_to_blob(record.file.into_uuid());
    let size = i64::try_from(record.size_bytes).unwrap_or(i64::MAX);
    let mtime = dt_to_text(record.mtime)?;
    let mut rows = conn
        .query(
            "SELECT w.library_id FROM media_files m \
             JOIN editions e ON e.id = m.edition_id \
             JOIN works w ON w.id = e.work_id \
             WHERE m.id = ?1 AND m.size_bytes = ?2 AND m.mtime = ?3 AND w.id = ?4 \
               AND w.kind = 'track'",
            vec![
                Value::Blob(file.clone()),
                size.into(),
                Value::Text(mtime.clone()),
                blob(record.work),
            ],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let library = LibraryId::from_uuid(blob_to_uuid(col_blob(
        &row.get_value(0).map_err(map_turso)?,
    )?)?);
    drop(rows);
    conn.execute(
        "INSERT INTO music_sonic \
            (work_id, file_id, size_bytes, mtime, model, heard, analysed_at, tagged_with) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT (work_id) DO UPDATE SET file_id = excluded.file_id, \
            size_bytes = excluded.size_bytes, mtime = excluded.mtime, model = excluded.model, \
            heard = excluded.heard, analysed_at = excluded.analysed_at, \
            tagged_with = excluded.tagged_with",
        turso::params![
            uuid_to_blob(record.work.into_uuid()),
            file,
            size,
            mtime,
            record.model.as_str(),
            i64::from(record.vector.is_some()),
            dt_to_text(record.analysed_at)?,
            record.tagged_with.as_str()
        ],
    )
    .await
    .map_err(map_turso)?;
    set_vector(
        conn,
        record.work,
        &record.model,
        record.vector.as_deref(),
        record.analysed_at,
    )
    .await?;
    set_tags(conn, record.work, &record.tags).await?;
    Ok(Some((library, "track", record.work, record.vector.clone())))
}

/// Replace `work`'s sonic vector, under any model, with `vector` under
/// `model`, or none.
async fn set_vector(
    conn: &Connection,
    work: WorkId,
    model: &str,
    vector: Option<&[f32]>,
    at: OffsetDateTime,
) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM embeddings WHERE target_kind = ?1 AND target_id = ?2",
        vec![Value::Text(SONIC_EMBEDDING_TARGET.into()), blob(work)],
    )
    .await
    .map_err(map_turso)?;
    if let Some(vector) = vector {
        conn.execute(
            "INSERT INTO embeddings \
                (target_kind, target_id, namespace, model_id, dimensions, vector_blob, updated_at) \
             VALUES (?1, ?2, ?3, ?3, ?4, ?5, ?6)",
            vec![
                Value::Text(SONIC_EMBEDDING_TARGET.into()),
                blob(work),
                Value::Text(model.to_string()),
                Value::Integer(vector.len() as i64),
                encode(vector)?,
                Value::Text(dt_to_text(at)?),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

/// Replace the moods and styles the analysis gave `work` with `wanted`. A
/// tag another source already gave it stays that source's.
async fn set_tags(conn: &Connection, work: WorkId, wanted: &[SonicTag]) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM tag_assignments WHERE target_kind = 'work' AND target_id = ?1 \
           AND source = ?2",
        vec![blob(work), Value::Text(SONIC_TAG_SOURCE.into())],
    )
    .await
    .map_err(map_turso)?;
    for draft in wanted {
        if draft.namespace != MOOD_TAG_NAMESPACE && draft.namespace != STYLE_TAG_NAMESPACE {
            continue;
        }
        let tag = match tags::get_by_slug(conn, &draft.namespace, &draft.slug).await? {
            Some(tag) => tag,
            None => {
                let tag = Tag {
                    id: TagId::new(),
                    namespace: draft.namespace.clone(),
                    slug: draft.slug.clone(),
                    display: draft.display.clone(),
                    parent_id: None,
                    metadata: parse_json("{}")?,
                };
                tags::upsert(conn, &tag).await?;
                tag
            }
        };
        conn.execute(
            "INSERT INTO tag_assignments (tag_id, target_kind, target_id, weight, source, metadata) \
             VALUES (?1, 'work', ?2, ?3, ?4, '{}') \
             ON CONFLICT (tag_id, target_kind, target_id) DO NOTHING",
            vec![
                Value::Blob(uuid_to_blob(tag.id.into_uuid())),
                blob(work),
                Value::Real(f64::from(draft.weight)),
                Value::Text(SONIC_TAG_SOURCE.into()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

/// Heard tracks whose tags are from other captions, with their vectors.
pub(crate) async fn to_retag(
    conn: &Connection,
    model: &str,
    tagged_with: &str,
    after: Option<WorkId>,
    limit: u32,
) -> StorageResult<Vec<noflex_storage::music_sonic::SonicRetag>> {
    // An empty blob sorts before every id.
    let after = after.map_or_else(Vec::new, |after| uuid_to_blob(after.into_uuid()));
    let mut rows = conn
        .query(
            "SELECT s.work_id, e.vector_blob FROM music_sonic s \
             JOIN embeddings e ON e.target_kind = ?1 AND e.target_id = s.work_id \
                AND e.namespace = ?2 \
             WHERE s.work_id > ?3 AND s.heard = 1 AND s.model = ?2 \
               AND (s.tagged_with IS NULL OR s.tagged_with != ?4) \
             ORDER BY s.work_id LIMIT ?5",
            vec![
                Value::Text(SONIC_EMBEDDING_TARGET.into()),
                Value::Text(model.to_string()),
                Value::Blob(after),
                Value::Text(tagged_with.to_string()),
                Value::Integer(limit.into()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(noflex_storage::music_sonic::SonicRetag {
            work: work_id(&row.get_value(0).map_err(map_turso)?)?,
            vector: decode(col_blob(&row.get_value(1).map_err(map_turso)?)?),
        });
    }
    Ok(out)
}

/// Replace `track`'s tags from the analysis and record whose they are.
pub(crate) async fn retag(
    conn: &Connection,
    track: WorkId,
    tags: &[SonicTag],
    tagged_with: &str,
) -> StorageResult<()> {
    set_tags(conn, track, tags).await?;
    conn.execute(
        "UPDATE music_sonic SET tagged_with = ?2 WHERE work_id = ?1",
        vec![blob(track), Value::Text(tagged_with.to_string())],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// The library, kind and parent of each of `works` that exists.
async fn works_of(
    conn: &Connection,
    works: &[WorkId],
) -> StorageResult<Vec<(WorkId, LibraryId, String, Option<WorkId>)>> {
    if works.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT id, library_id, kind, parent_id FROM works WHERE id IN ({})",
        placeholders(1, works.len())
    );
    let mut rows = conn
        .query(&sql, works.iter().map(|w| blob(*w)).collect::<Vec<_>>())
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        let parent = match get(3)? {
            Value::Blob(parent) => Some(WorkId::from_uuid(blob_to_uuid(&parent)?)),
            _ => None,
        };
        out.push((
            work_id(&get(0)?)?,
            LibraryId::from_uuid(blob_to_uuid(col_blob(&get(1)?)?)?),
            col_text(&get(2)?)?.to_string(),
            parent,
        ));
    }
    Ok(out)
}

/// The sonic vectors under `model`, and sonic tags, of `parent`'s children
/// of `kind`.
async fn children(
    conn: &Connection,
    parent: WorkId,
    kind: &str,
    model: &str,
) -> StorageResult<(Vec<Vec<f32>>, Vec<(String, String, String, f32)>)> {
    let mut rows = conn
        .query(
            "SELECT e.vector_blob FROM works w INDEXED BY works_parent_idx \
             CROSS JOIN embeddings e INDEXED BY sqlite_autoindex_embeddings_1 \
                ON e.target_kind = ?3 AND e.target_id = w.id AND e.namespace = ?4 \
             WHERE w.parent_id = ?1 AND w.kind = ?2",
            vec![
                blob(parent),
                Value::Text(kind.into()),
                Value::Text(SONIC_EMBEDDING_TARGET.into()),
                Value::Text(model.into()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut vectors = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        vectors.push(decode(col_blob(&row.get_value(0).map_err(map_turso)?)?));
    }
    drop(rows);
    let mut rows = conn
        .query(
            "SELECT t.namespace, t.slug, t.display, a.weight FROM works w INDEXED BY works_parent_idx \
             CROSS JOIN tag_assignments a ON a.target_kind = 'work' AND a.target_id = w.id \
             CROSS JOIN tags t ON t.id = a.tag_id \
             WHERE w.parent_id = ?1 AND w.kind = ?2 AND a.source = ?3",
            vec![
                blob(parent),
                Value::Text(kind.into()),
                Value::Text(SONIC_TAG_SOURCE.into()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut tags = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        let weight = match get(3)? {
            Value::Real(weight) => weight as f32,
            Value::Integer(weight) => weight as f32,
            _ => 1.0,
        };
        tags.push((
            col_text(&get(0)?)?.to_string(),
            col_text(&get(1)?)?.to_string(),
            col_text(&get(2)?)?.to_string(),
            weight,
        ));
    }
    Ok((vectors, tags))
}

/// The tags at least half of `of` things carry, each with its mean weight
/// among them, most carried first.
fn carried_by_half(of: usize, tags: Vec<(String, String, String, f32)>) -> Vec<SonicTag> {
    let mut counted: Vec<(SonicTag, usize)> = Vec::new();
    for (namespace, slug, display, weight) in tags {
        match counted
            .iter_mut()
            .find(|(tag, _)| tag.namespace == namespace && tag.slug == slug)
        {
            Some((tag, n)) => {
                tag.weight += weight;
                *n += 1;
            }
            None => counted.push((
                SonicTag {
                    namespace,
                    slug,
                    display,
                    weight,
                },
                1,
            )),
        }
    }
    let mut kept: Vec<(SonicTag, usize)> = counted
        .into_iter()
        .filter(|(_, n)| of > 0 && n * 2 >= of)
        .map(|(mut tag, n)| {
            tag.weight /= n as f32;
            (tag, n)
        })
        .collect();
    kept.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.weight.total_cmp(&a.0.weight)));
    kept.into_iter().map(|(tag, _)| tag).collect()
}

/// Average `parent` from its children of `kind`, returning its change.
async fn roll_up_one(
    conn: &Connection,
    model: &str,
    (parent, library): (WorkId, LibraryId),
    (parent_kind, child_kind): (&'static str, &str),
) -> StorageResult<Changed> {
    let (vectors, child_tags) = children(conn, parent, child_kind, model).await?;
    let vector = mean_direction(vectors.iter().map(Vec::as_slice));
    let tags = if vector.is_some() {
        carried_by_half(vectors.len(), child_tags)
    } else {
        Vec::new()
    };
    set_vector(
        conn,
        parent,
        model,
        vector.as_deref(),
        OffsetDateTime::now_utc(),
    )
    .await?;
    set_tags(conn, parent, &tags).await?;
    Ok((library, parent_kind, parent, vector))
}

/// Average `tracks`' albums, then those albums' artists. Serial: it writes
/// assignments to works another write may be deleting.
pub(crate) async fn roll_up(
    conn: &Connection,
    model: &str,
    tracks: &[WorkId],
) -> StorageResult<Vec<Changed>> {
    let mut changed = Vec::new();
    let mut albums: Vec<WorkId> = Vec::new();
    for (_, _, kind, parent) in works_of(conn, tracks).await? {
        if let (Some(parent), "track") = (parent, kind.as_str())
            && !albums.contains(&parent)
        {
            albums.push(parent);
        }
    }
    let mut artists: Vec<WorkId> = Vec::new();
    for (album, library, kind, parent) in works_of(conn, &albums).await? {
        if kind != "album" {
            continue;
        }
        changed.push(roll_up_one(conn, model, (album, library), ("album", "track")).await?);
        if let Some(artist) = parent
            && !artists.contains(&artist)
        {
            artists.push(artist);
        }
    }
    for (artist, library, kind, _) in works_of(conn, &artists).await? {
        if kind != "artist" {
            continue;
        }
        changed.push(roll_up_one(conn, model, (artist, library), ("artist", "album")).await?);
    }
    Ok(changed)
}

/// Drop sonic vectors whose work is gone.
pub(crate) async fn prune(conn: &Connection) -> StorageResult<u64> {
    conn.execute(
        "DELETE FROM embeddings WHERE target_kind = ?1 \
           AND target_id NOT IN (SELECT id FROM works)",
        vec![Value::Text(SONIC_EMBEDDING_TARGET.into())],
    )
    .await
    .map_err(map_turso)
}

/// `work`'s library, kind (`track`, `album` or `artist`), and sonic vector
/// with the model it's under.
pub(crate) async fn vector_of(
    conn: &Connection,
    work: WorkId,
) -> StorageResult<Option<(LibraryId, &'static str, String, Vec<f32>)>> {
    let mut rows = conn
        .query(
            "SELECT w.library_id, w.kind, e.namespace, e.vector_blob FROM works w \
             JOIN embeddings e ON e.target_kind = ?2 AND e.target_id = w.id \
             WHERE w.id = ?1",
            vec![blob(work), Value::Text(SONIC_EMBEDDING_TARGET.into())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let get = |i| row.get_value(i).map_err(map_turso);
    let kind = match col_text(&get(1)?)? {
        "track" => "track",
        "album" => "album",
        "artist" => "artist",
        _ => return Ok(None),
    };
    Ok(Some((
        LibraryId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
        kind,
        col_text(&get(2)?)?.to_string(),
        decode(col_blob(&get(3)?)?),
    )))
}

/// Every sonic vector of `library`'s works of `kind` under `namespace`.
pub(crate) async fn read_all(
    conn: &Connection,
    library: LibraryId,
    kind: &str,
    namespace: &str,
) -> StorageResult<crate::vector_index::Flat> {
    let mut flat = crate::vector_index::Flat::default();
    let mut rows = conn
        .query(
            "SELECT e.target_id, e.vector_blob FROM works w INDEXED BY works_library_kind \
             CROSS JOIN embeddings e INDEXED BY sqlite_autoindex_embeddings_1 \
                ON e.target_kind = ?1 AND e.target_id = w.id AND e.namespace = ?2 \
             WHERE w.library_id = ?3 AND w.kind = ?4",
            vec![
                Value::Text(SONIC_EMBEDDING_TARGET.into()),
                Value::Text(namespace.to_string()),
                Value::Blob(uuid_to_blob(library.into_uuid())),
                Value::Text(kind.to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        flat.upsert(
            work_id(&row.get_value(0).map_err(map_turso)?)?,
            &decode(col_blob(&row.get_value(1).map_err(map_turso)?)?),
        );
    }
    Ok(flat)
}

/// Those of `works` in `library` that `user` can see, of `kind`, with their
/// sonic vector under `namespace`, scored exactly against `vector`, best
/// first.
pub(crate) async fn score(
    conn: &Connection,
    (library, kind, namespace): (LibraryId, &str, &str),
    vector: &[f32],
    user: noflex_core::UserId,
    works: &[WorkId],
) -> StorageResult<Vec<(WorkId, f32)>> {
    let query = encode(vector)?;
    let mut by_work = HashMap::new();
    for chunk in works.chunks(200) {
        let mut params = vec![
            Value::Text(namespace.to_string()),
            query.clone(),
            Value::Integer(vector.len() as i64),
            Value::Blob(uuid_to_blob(library.into_uuid())),
            Value::Text(kind.to_string()),
            Value::Blob(uuid_to_blob(user.into_uuid())),
        ];
        let first = params.len() + 1;
        params.extend(chunk.iter().map(|w| blob(*w)));
        let ids = (first..first + chunk.len())
            .map(|i| format!("(?{i})"))
            .collect::<Vec<_>>()
            .join(",");
        let visible = crate::repo::restrictions::accessible_work_predicate("w", 6);
        // Driven from the candidates, as an IN list would scan embeddings.
        let sql = format!(
            "WITH candidates(work_id) AS (VALUES {ids}) \
             SELECT c.work_id, vector_distance_cos(e.vector_blob, ?2) \
             FROM candidates c \
             CROSS JOIN embeddings e INDEXED BY sqlite_autoindex_embeddings_1 \
                 ON e.target_kind = 'sonic' AND e.target_id = c.work_id AND e.namespace = ?1 \
             CROSS JOIN works w ON w.id = c.work_id \
             WHERE e.dimensions = ?3 AND w.library_id = ?4 AND w.kind = ?5 AND {visible}"
        );
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            if let Value::Real(distance) = row.get_value(1).map_err(map_turso)? {
                by_work
                    .entry(work_id(&row.get_value(0).map_err(map_turso)?)?)
                    .or_insert((1.0 - distance) as f32);
            }
        }
    }
    let mut out: Vec<_> = works
        .iter()
        .filter_map(|work| by_work.remove(work).map(|score| (*work, score)))
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(out)
}

/// Those of `candidates` with no sonic vector under `namespace` any more.
pub(crate) async fn without_vector(
    conn: &Connection,
    namespace: &str,
    candidates: &[WorkId],
) -> StorageResult<Vec<WorkId>> {
    let mut gone = Vec::new();
    for chunk in candidates.chunks(200) {
        let mut params = vec![Value::Text(namespace.to_string())];
        params.extend(chunk.iter().map(|w| blob(*w)));
        let ids = (2..2 + chunk.len())
            .map(|i| format!("(?{i})"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "WITH candidates(work_id) AS (VALUES {ids}) \
             SELECT c.work_id FROM candidates c WHERE NOT EXISTS \
                 (SELECT 1 FROM embeddings e INDEXED BY sqlite_autoindex_embeddings_1 \
                  WHERE e.target_kind = 'sonic' AND e.target_id = c.work_id AND e.namespace = ?1)"
        );
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            gone.push(work_id(&row.get_value(0).map_err(map_turso)?)?);
        }
    }
    Ok(gone)
}

/// What tells one recording from another: its ISRC, and its title's sort
/// key with its credit, folded.
pub(crate) async fn recordings(
    conn: &Connection,
    tracks: &[WorkId],
) -> StorageResult<HashMap<WorkId, (Option<String>, String)>> {
    if tracks.is_empty() {
        return Ok(HashMap::new());
    }
    let sql = format!(
        "SELECT t.work_id, t.isrc, w.title_key, t.artist_credit FROM music_tracks t \
         JOIN works w ON w.id = t.work_id WHERE t.work_id IN ({})",
        placeholders(1, tracks.len())
    );
    let mut rows = conn
        .query(&sql, tracks.iter().map(|w| blob(*w)).collect::<Vec<_>>())
        .await
        .map_err(map_turso)?;
    let mut out = HashMap::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        let isrc = col_text_opt(&get(1)?)?
            .map(|isrc| isrc.trim().to_ascii_uppercase())
            .filter(|isrc| !isrc.is_empty());
        let title = format!(
            "{}\u{1f}{}",
            col_text(&get(2)?)?,
            col_text(&get(3)?)?.trim().to_lowercase()
        );
        out.insert(work_id(&get(0)?)?, (isrc, title));
    }
    Ok(out)
}

/// `works`, as works, in the order given.
pub(crate) async fn works_in_order(
    conn: &Connection,
    works: &[WorkId],
) -> StorageResult<Vec<Work>> {
    if works.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "{} WHERE id IN ({})",
        crate::repo::list_works::SELECT_BASE,
        placeholders(1, works.len())
    );
    let mut rows = conn
        .query(&sql, works.iter().map(|w| blob(*w)).collect::<Vec<_>>())
        .await
        .map_err(map_turso)?;
    let mut by_id = HashMap::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let work = crate::repo::works::row_to_work(&row)?;
        by_id.insert(work.id, work);
    }
    Ok(works.iter().filter_map(|id| by_id.remove(id)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(slug: &str, weight: f32) -> (String, String, String, f32) {
        ("mood".into(), slug.into(), slug.into(), weight)
    }

    #[test]
    fn a_parent_carries_what_half_its_children_do() {
        let kept = carried_by_half(
            4,
            vec![
                tag("calm", 0.4),
                tag("calm", 0.6),
                tag("calm", 0.5),
                tag("dark", 0.9),
                tag("dark", 0.7),
                tag("happy", 1.0),
            ],
        );
        let slugs: Vec<_> = kept.iter().map(|t| t.slug.as_str()).collect();
        assert_eq!(slugs, ["calm", "dark"]);
        assert!((kept[0].weight - 0.5).abs() < 1e-6);
        assert!((kept[1].weight - 0.8).abs() < 1e-6);
        assert!(carried_by_half(0, vec![tag("calm", 1.0)]).is_empty());
    }
}
