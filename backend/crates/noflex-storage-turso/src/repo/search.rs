// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{EmbeddingTarget, WorkId, text::title_sort_key};
use noflex_storage::{
    domain::{EmbeddingEndpoint, EmbeddingModel, InferenceDevice, LocalEmbeddingModel, Work},
    error::{StorageError, StorageResult},
    query::{Page, PageCursor, SearchFilters},
    search::{ExactTitleMatch, MATCHED_CREDITS, MATCHED_TITLE, SearchHit, VectorHit},
};
use turso::{Connection, Value};
use uuid::Uuid;

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_int_opt, col_text, col_text_opt, dt_to_text,
        parse_json, to_json, uuid_to_blob,
    },
    error::map_turso,
    repo::works::row_to_work,
};

/// Words past this many, and characters past this many in a word, don't
/// narrow a search further; capping them keeps a pasted essay a valid query.
const MAX_QUERY_WORDS: usize = 16;
const MAX_WORD_CHARS: usize = 40;

// A season, episode or track that only repeats its show's name or credits.
const EPISODIC: &str = "w.kind IN ('season', 'episode', 'track')";

// Works whose names match ?1, from the n-gram index.
const NAMED: &str = "(SELECT n.id FROM works n WHERE fts_match(n.title, n.sort_title, ?1))";

// Works crediting someone whose name matches ?1. Each FTS lookup sits alone
// in its own subquery: the engine only consults the index for a single table.
// The unary `+` keeps Turso from walking every work's assignments down
// `tag_assignments_target` (100 ms for 130k) instead of seeking each matched tag.
const CREDITED: &str = "(SELECT ta.target_id FROM tag_assignments ta \
    WHERE +ta.target_kind = 'work' AND ta.tag_id IN \
        (SELECT t.id FROM tags t WHERE fts_match(t.display, ?1) AND t.namespace = 'person'))";

/// N-gram scores can't tell where in a name a match falls. ?2 is the query as
/// typed, ?3 its start, ?4 the start of a word. No LIMIT: with one, the engine
/// may cut the index's matches short before sorting them this way.
const TITLE_TIER: &str = "SELECT w.id, fts_score(w.title, w.sort_title, ?1) AS score, \
    CASE WHEN w.title LIKE ?2 ESCAPE '\\' OR w.sort_title LIKE ?2 ESCAPE '\\' THEN 0 \
        WHEN w.title LIKE ?3 ESCAPE '\\' OR w.sort_title LIKE ?3 ESCAPE '\\' THEN 1 \
        WHEN w.title LIKE ?4 ESCAPE '\\' THEN 2 \
        ELSE 3 END AS placement, w.parent_id IS NOT NULL AS child \
    FROM works w WHERE fts_match(w.title, w.sort_title, ?1)";
const CREDITS_TIER: &str = "SELECT w.id, 0.0 AS score, 0 AS placement FROM works w WHERE w.id IN ";
const SYNOPSIS_TIER: &str = "SELECT w.id, fts_score(w.overview, ?2) AS score, 0 AS placement \
    FROM works w WHERE fts_match(w.overview, ?2)";

/// A search as query strings for the Tantivy indexes, built from the words
/// alone so nothing typed is read as query syntax.
#[derive(Debug, PartialEq)]
struct LexicalQuery {
    /// Every word must appear somewhere in a name, the whole query in order
    /// ranking higher. Names index n-grams, so a quoted word matches wherever
    /// it occurs inside one.
    names: String,
    /// The same over a synopsis's whole words; `None` when no word has a
    /// letter or digit to look for.
    synopsis: Option<String>,
}

impl LexicalQuery {
    /// `None` for a query with nothing to look for.
    fn parse(text: &str) -> Option<Self> {
        let words: Vec<String> = text
            .split_whitespace()
            .map(|word| {
                word.chars()
                    .filter(|c| !matches!(c, '"' | '\\'))
                    .take(MAX_WORD_CHARS)
                    .collect::<String>()
            })
            .filter(|word| !word.is_empty())
            .take(MAX_QUERY_WORDS)
            .collect();
        if words.is_empty() {
            return None;
        }
        let worded: Vec<String> = words
            .iter()
            .filter(|word| word.chars().any(char::is_alphanumeric))
            .cloned()
            .collect();
        Some(Self {
            names: Self::all_of(&words),
            synopsis: (!worded.is_empty()).then(|| Self::all_of(&worded)),
        })
    }

    fn all_of(words: &[String]) -> String {
        let mut query = words
            .iter()
            .map(|word| format!("+\"{word}\""))
            .collect::<Vec<_>>()
            .join(" ");
        if words.len() > 1 {
            query.push_str(&format!(" \"{}\"", words.join(" ")));
        }
        query
    }
}

/// A year-like number can itself be a title, so only consider it after a title.
fn split_title_year(text: &str) -> Option<(&str, i64)> {
    let (title, year) = text.trim_end().rsplit_once(char::is_whitespace)?;
    let year = year
        .strip_prefix('(')
        .and_then(|year| year.strip_suffix(')'))
        .unwrap_or(year);
    if year.len() != 4
        || !year.bytes().all(|byte| byte.is_ascii_digit())
        || !title.chars().any(char::is_alphanumeric)
    {
        return None;
    }
    let year = year.parse().ok()?;
    (1900..=2099).contains(&year).then_some((title, year))
}

/// A show matching the query already answers it, and its episodes' synopses tend
/// to repeat its name, as their credits do its regular cast. Episodes matching on
/// their own title come first anyway, and guest stars the show doesn't credit
/// still count.
fn not_just_echoing_its_series_sql() -> String {
    let grandparent = "(SELECT p.parent_id FROM works p WHERE p.id = w.parent_id)";
    format!(
        " AND (NOT {EPISODIC} OR NOT (COALESCE(w.parent_id IN {NAMED}, 0) \
             OR COALESCE(w.parent_id IN {CREDITED}, 0) \
             OR COALESCE({grandparent} IN {NAMED}, 0) \
             OR COALESCE({grandparent} IN {CREDITED}, 0)))"
    )
}

const EMB_UPSERT: &str = "INSERT INTO embeddings (target_kind, target_id, namespace, model_id, dimensions, vector_blob, updated_at) \
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
    ON CONFLICT(target_kind, target_id, namespace, model_id) DO UPDATE SET \
        dimensions = excluded.dimensions, \
        vector_blob = excluded.vector_blob, \
        updated_at = excluded.updated_at";

// Joins `works` so filters apply before scoring and truncation. A season or
// episode with no synopsis embeds as little more than "Episode 3", which says
// nothing about it yet sits near every query, so it can only match by name.
// The engine scores each stored vector against ?2 in place, with SIMD, and
// keeps only the nearest; checking the length first skips a corrupt row rather
// than failing the query on it.
const EMB_NEAREST: &str = "SELECT e.target_id, vector_distance_cos(e.vector_blob, ?2) AS distance \
    FROM embeddings e JOIN works w ON e.target_kind = 'work' AND e.target_id = w.id \
    WHERE e.namespace = ?1 AND e.dimensions = ?3 AND length(e.vector_blob) = ?4 \
    AND (w.kind NOT IN ('season', 'episode') OR COALESCE(w.overview, '') <> '')";

// Anti-join on `embeddings` for the backfill sweep. Ordering by `w.id`
// keeps the keyset cursor stable: a work's id is fixed at upsert, so
// the same page can be re-resumed after a crash.
/// Works in a Photos library never go to the text embedder, which an
/// administrator may point at a remote service: a photo's title is its file
/// name, and its owner's alone.
const MISSING_EMBEDDING: &str = "SELECT w.id, w.kind, w.parent_id, w.library_id, w.title, w.sort_title, \
    w.year, w.release_date, w.overview, w.external_ids_json, w.index_number, w.index_end, \
    w.parent_index, w.metadata_status, w.added_at, w.updated_at, w.tagline, w.original_title, \
    w.community_rating, w.locked_fields_json, w.metadata_provider, w.scan_key \
    FROM works w \
    WHERE NOT EXISTS (SELECT 1 FROM embeddings e \
        WHERE e.target_kind = 'work' AND e.target_id = w.id AND e.namespace = ?1) \
    AND NOT EXISTS (SELECT 1 FROM photo_libraries pl WHERE pl.library_id = w.library_id)";

pub(crate) async fn search_lexical(
    conn: &Connection,
    query: &str,
    filters: &SearchFilters,
    access_user_id: Option<noflex_core::UserId>,
    limit: u32,
) -> StorageResult<Vec<SearchHit>> {
    let text = query.trim();
    let Some(query) = LexicalQuery::parse(text) else {
        return Ok(Vec::new());
    };
    let names = Value::Text(query.names);
    let phrase = escape_like(text);
    let mut tiers = vec![
        (
            TITLE_TIER.to_string(),
            vec![
                names.clone(),
                Value::Text(phrase.clone()),
                Value::Text(format!("{phrase}%")),
                Value::Text(format!("% {phrase}%")),
            ],
            MATCHED_TITLE,
        ),
        (
            format!("{CREDITS_TIER}{CREDITED}"),
            vec![names.clone()],
            MATCHED_CREDITS,
        ),
    ];
    if let Some(synopsis) = query.synopsis {
        tiers.push((
            SYNOPSIS_TIER.to_string(),
            vec![names, Value::Text(synopsis)],
            "overview",
        ));
    }

    let limit = limit as usize;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (index, (mut sql, mut params, matched)) in tiers.into_iter().enumerate() {
        if out.len() >= limit {
            break;
        }
        // Asking for episodes by kind means wanting them, however they matched.
        if index > 0 && filters.kinds.is_empty() {
            sql.push_str(&not_just_echoing_its_series_sql());
        }
        push_search_filters(&mut sql, &mut params, filters);
        if let Some(user) = access_user_id {
            push_access_filter(&mut sql, &mut params, user, "w");
        }
        if matched == MATCHED_TITLE {
            sql.push_str(&format!(
                " ORDER BY placement <> 0, CASE WHEN placement = 0 THEN child ELSE {EPISODIC} END"
            ));
        } else {
            sql.push_str(&format!(" ORDER BY {EPISODIC}"));
        }
        sql.push_str(", placement, score DESC, w.added_at DESC, w.id");
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while out.len() < limit {
            let Some(row) = rows.next().await.map_err(map_turso)? else {
                break;
            };
            let work = WorkId::from_uuid(blob_to_uuid(col_blob(
                &row.get_value(0).map_err(map_turso)?,
            )?)?);
            if seen.insert(work) {
                let exact_title = if matched == MATCHED_TITLE
                    && col_int(&row.get_value(2).map_err(map_turso)?)? == 0
                {
                    Some(ExactTitleMatch::Literal {
                        top_level: col_int(&row.get_value(3).map_err(map_turso)?)? == 0,
                    })
                } else {
                    None
                };
                out.push(SearchHit {
                    work,
                    access_checked: access_user_id.is_some(),
                    exact_title,
                    score: 0.0,
                    similarity: None,
                    matched_fields: vec![matched.to_string()],
                });
            }
        }
        drop(rows);
        if matched == MATCHED_TITLE {
            let literal_end = out.partition_point(|hit| hit.exact_title.is_some());
            if literal_end < limit {
                let mut indexed =
                    indexed_title_hits(conn, text, None, filters, access_user_id, limit).await?;
                // Turso doesn't seek an IN list on an explicitly named index.
                if indexed.len() < limit
                    && let Some((title, year)) = split_title_year(text)
                {
                    indexed.extend(
                        indexed_title_hits(conn, title, Some(year), filters, access_user_id, limit)
                            .await?,
                    );
                }
                if !indexed.is_empty() {
                    out.splice(literal_end..literal_end, indexed);
                    seen.clear();
                    out.retain(|hit| seen.insert(hit.work));
                    out.truncate(limit);
                }
            }
        }
    }
    Ok(out)
}

/// Keep title-key lookups separate so the FTS tier still uses its index.
async fn indexed_title_hits(
    conn: &Connection,
    phrase: &str,
    year: Option<i64>,
    filters: &SearchFilters,
    access_user_id: Option<noflex_core::UserId>,
    limit: usize,
) -> StorageResult<Vec<SearchHit>> {
    let mut sql = String::from(
        "SELECT w.id, w.parent_id IS NULL AS top_level \
         FROM works w INDEXED BY works_title WHERE w.title_key = ?1",
    );
    let mut params = vec![Value::Text(title_sort_key(phrase))];
    if let Some(year) = year {
        sql.push_str(" AND w.year = ?2");
        params.push(Value::Integer(year));
    }
    push_search_filters(&mut sql, &mut params, filters);
    if let Some(user) = access_user_id {
        push_access_filter(&mut sql, &mut params, user, "w");
    } else {
        sql.push_str(" AND ");
        sql.push_str(&crate::repo::restrictions::outside_photo_libraries("w"));
    }
    sql.push_str(&format!(
        " ORDER BY top_level DESC, w.added_at DESC, w.id LIMIT ?{}",
        params.len() + 1
    ));
    params.push(Value::Integer(limit as i64));
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut hits = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let work = WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?);
        let top_level = col_int(&row.get_value(1).map_err(map_turso)?)? != 0;
        let exact_title = if year.is_some() {
            ExactTitleMatch::YearQualified { top_level }
        } else {
            ExactTitleMatch::Normalized { top_level }
        };
        hits.push(SearchHit {
            work,
            access_checked: access_user_id.is_some(),
            exact_title: Some(exact_title),
            score: 0.0,
            similarity: None,
            matched_fields: vec![MATCHED_TITLE.to_string()],
        });
    }
    Ok(hits)
}

pub(crate) async fn active_embedding_model(
    conn: &Connection,
) -> StorageResult<Option<EmbeddingModel>> {
    let mut rows = conn
        .query(
            "SELECT namespace, model_id, dimensions FROM embedding_index WHERE id = 1",
            (),
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    Ok(Some(EmbeddingModel {
        namespace: col_text(&row.get_value(0).map_err(map_turso)?)?.to_string(),
        model_id: col_text(&row.get_value(1).map_err(map_turso)?)?.to_string(),
        dimensions: col_int(&row.get_value(2).map_err(map_turso)?)? as u32,
    }))
}

pub(crate) async fn activate_embedding_model(
    conn: &Connection,
    model: &EmbeddingModel,
) -> StorageResult<Option<EmbeddingModel>> {
    let previous = active_embedding_model(conn).await?;
    if previous.as_ref() == Some(model) {
        return Ok(None);
    }
    conn.execute(
        "DELETE FROM embeddings WHERE namespace = ?1 AND (model_id <> ?2 OR dimensions <> ?3)",
        vec![
            Value::Text(model.namespace.clone()),
            Value::Text(model.model_id.clone()),
            Value::Integer(i64::from(model.dimensions)),
        ],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "INSERT INTO embedding_index (id, namespace, model_id, dimensions, activated_at) \
         VALUES (1, ?1, ?2, ?3, ?4) \
         ON CONFLICT(id) DO UPDATE SET namespace = excluded.namespace, \
             model_id = excluded.model_id, dimensions = excluded.dimensions, \
             activated_at = excluded.activated_at",
        vec![
            Value::Text(model.namespace.clone()),
            Value::Text(model.model_id.clone()),
            Value::Integer(i64::from(model.dimensions)),
            Value::Text(dt_to_text(time::OffsetDateTime::now_utc())?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(previous)
}

pub(crate) async fn prune_embeddings(conn: &Connection, namespace: &str) -> StorageResult<u64> {
    conn.execute(
        // Photos' and music's vectors are their own models', which the text
        // embedder's changes don't touch.
        "DELETE FROM embeddings WHERE namespace <> ?1 \
         AND target_kind NOT IN ('photo', 'detection', 'sonic')",
        vec![Value::Text(namespace.to_string())],
    )
    .await
    .map_err(map_turso)
}

pub(crate) async fn embedding_endpoint(
    conn: &Connection,
) -> StorageResult<Option<EmbeddingEndpoint>> {
    let mut rows = conn
        .query(
            "SELECT url, api_key, model, dimensions, request_dimensions, query_prefix, \
             document_prefix FROM embedding_endpoint WHERE id = 1",
            (),
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    Ok(Some(EmbeddingEndpoint {
        url: col_text(&row.get_value(0).map_err(map_turso)?)?.to_string(),
        api_key: col_text_opt(&row.get_value(1).map_err(map_turso)?)?,
        model: col_text(&row.get_value(2).map_err(map_turso)?)?.to_string(),
        dimensions: col_int(&row.get_value(3).map_err(map_turso)?)? as u32,
        request_dimensions: col_int_opt(&row.get_value(4).map_err(map_turso)?)?
            .map(|dimensions| dimensions as u32),
        query_prefix: col_text(&row.get_value(5).map_err(map_turso)?)?.to_string(),
        document_prefix: col_text(&row.get_value(6).map_err(map_turso)?)?.to_string(),
    }))
}

/// One column of the `search_settings` row, as JSON, or None while unset.
async fn search_setting<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    column: &str,
) -> StorageResult<Option<T>> {
    let mut rows = conn
        .query(
            &format!("SELECT {column} FROM search_settings WHERE id = 1"),
            (),
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    col_text_opt(&row.get_value(0).map_err(map_turso)?)?
        .map(|json| parse_json(&json))
        .transpose()
}

async fn set_search_setting<T: serde::Serialize>(
    conn: &Connection,
    column: &str,
    value: Option<&T>,
) -> StorageResult<()> {
    let value = value
        .map(to_json)
        .transpose()?
        .map_or(Value::Null, Value::Text);
    conn.execute(
        &format!(
            "INSERT INTO search_settings (id, {column}) VALUES (1, ?1) \
             ON CONFLICT(id) DO UPDATE SET {column} = excluded.{column}"
        ),
        vec![value],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn local_embedding_model(
    conn: &Connection,
) -> StorageResult<Option<LocalEmbeddingModel>> {
    search_setting(conn, "local_model").await
}

pub(crate) async fn set_local_embedding_model(
    conn: &Connection,
    model: Option<&LocalEmbeddingModel>,
) -> StorageResult<()> {
    set_search_setting(conn, "local_model", model).await
}

pub(crate) async fn workload_devices(
    conn: &Connection,
) -> StorageResult<Vec<(String, InferenceDevice)>> {
    let mut rows = conn
        .query(
            "SELECT workload, device FROM inference_workloads ORDER BY workload",
            (),
        )
        .await
        .map_err(map_turso)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let workload = col_text(&row.get_value(0).map_err(map_turso)?)?.to_string();
        let device = parse_json(col_text(&row.get_value(1).map_err(map_turso)?)?)?;
        found.push((workload, device));
    }
    Ok(found)
}

pub(crate) async fn set_workload_device(
    conn: &Connection,
    workload: &str,
    device: Option<InferenceDevice>,
) -> StorageResult<()> {
    match device {
        Some(device) => conn
            .execute(
                "INSERT INTO inference_workloads (workload, device) VALUES (?1, ?2) \
                 ON CONFLICT(workload) DO UPDATE SET device = excluded.device",
                vec![
                    Value::Text(workload.to_string()),
                    Value::Text(to_json(&device)?),
                ],
            )
            .await
            .map_err(map_turso)?,
        None => conn
            .execute(
                "DELETE FROM inference_workloads WHERE workload = ?1",
                vec![Value::Text(workload.to_string())],
            )
            .await
            .map_err(map_turso)?,
    };
    Ok(())
}

pub(crate) async fn set_embedding_endpoint(
    conn: &Connection,
    endpoint: Option<&EmbeddingEndpoint>,
) -> StorageResult<()> {
    let Some(endpoint) = endpoint else {
        conn.execute("DELETE FROM embedding_endpoint", ())
            .await
            .map_err(map_turso)?;
        return Ok(());
    };
    conn.execute(
        "INSERT INTO embedding_endpoint (id, url, api_key, model, dimensions, \
             request_dimensions, query_prefix, document_prefix) \
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT(id) DO UPDATE SET url = excluded.url, api_key = excluded.api_key, \
             model = excluded.model, dimensions = excluded.dimensions, \
             request_dimensions = excluded.request_dimensions, \
             query_prefix = excluded.query_prefix, document_prefix = excluded.document_prefix",
        vec![
            Value::Text(endpoint.url.clone()),
            endpoint.api_key.clone().map_or(Value::Null, Value::Text),
            Value::Text(endpoint.model.clone()),
            Value::Integer(i64::from(endpoint.dimensions)),
            endpoint
                .request_dimensions
                .map_or(Value::Null, |dimensions| {
                    Value::Integer(i64::from(dimensions))
                }),
            Value::Text(endpoint.query_prefix.clone()),
            Value::Text(endpoint.document_prefix.clone()),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// # Errors
///
/// [`StorageError::InvalidInput`] for a vector holding NaN or an infinity,
/// which every distance from it would be.
pub(crate) async fn upsert_embedding(
    conn: &Connection,
    target: EmbeddingTarget,
    namespace: &str,
    model_id: &str,
    vector: &[f32],
) -> StorageResult<()> {
    if !vector.iter().all(|value| value.is_finite()) {
        return Err(StorageError::InvalidInput(
            "embedding holds a non-finite value".to_string(),
        ));
    }
    let (kind, id) = emb_target_parts(&target);
    let params: Vec<Value> = vec![
        Value::Text(kind.to_string()),
        Value::Blob(uuid_to_blob(id)),
        Value::Text(namespace.to_string()),
        Value::Text(model_id.to_string()),
        Value::Integer(vector.len() as i64),
        Value::Blob(encode_embedding(vector)),
        Value::Text(dt_to_text(time::OffsetDateTime::now_utc())?),
    ];
    conn.execute(EMB_UPSERT, params).await.map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn search_vector(
    conn: &Connection,
    namespace: &str,
    query_vector: &[f32],
    filters: &SearchFilters,
    access_user_id: Option<noflex_core::UserId>,
    limit: u32,
) -> StorageResult<Vec<VectorHit>> {
    let dimensions = query_vector.len() as i64;
    let mut params = vec![
        Value::Text(namespace.to_string()),
        Value::Blob(encode_embedding(query_vector)),
        Value::Integer(dimensions),
        Value::Integer(dimensions * std::mem::size_of::<f32>() as i64),
    ];
    let mut sql = String::from(EMB_NEAREST);
    push_search_filters(&mut sql, &mut params, filters);
    if let Some(user) = access_user_id {
        push_access_filter(&mut sql, &mut params, user, "w");
    }
    sql.push_str(&format!(
        " ORDER BY distance, e.target_id, e.model_id LIMIT ?{}",
        params.len() + 1
    ));
    params.push(Value::Integer(i64::from(limit)));
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let work = blob_to_uuid(col_blob(&row.get_value(0).map_err(map_turso)?)?)?;
        let distance = match row.get_value(1).map_err(map_turso)? {
            Value::Real(distance) => distance,
            other => {
                return Err(crate::error::backend_msg(format!(
                    "vector distance is not a number: {other:?}"
                )));
            }
        };
        out.push(VectorHit {
            work: WorkId::from_uuid(work),
            similarity: cosine_similarity(distance),
        });
    }
    Ok(out)
}

pub(crate) async fn delete_work_embeddings(conn: &Connection, work: WorkId) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM embeddings WHERE target_kind = 'work' AND target_id = ?1",
        vec![Value::Blob(uuid_to_blob(work.into_uuid()))],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn work_embeddings(
    conn: &Connection,
    namespace: &str,
    works: &[WorkId],
) -> StorageResult<Vec<(WorkId, Vec<f32>)>> {
    if works.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = (0..works.len())
        .map(|index| format!("?{}", index + 2))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT target_id, dimensions, vector_blob FROM embeddings \
         WHERE namespace = ?1 AND target_kind = 'work' AND target_id IN ({placeholders})"
    );
    let mut params = vec![Value::Text(namespace.to_string())];
    params.extend(
        works
            .iter()
            .map(|work| Value::Blob(uuid_to_blob(work.into_uuid()))),
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let target_id = blob_to_uuid(col_blob(&row.get_value(0).map_err(map_turso)?)?)?;
        let dimensions = col_int(&row.get_value(1).map_err(map_turso)?)?;
        let Value::Blob(bytes) = row.get_value(2).map_err(map_turso)? else {
            continue;
        };
        let Some(vector) = decode_embedding(&bytes, dimensions) else {
            tracing::warn!(%target_id, dimensions, "skipping corrupt embedding");
            continue;
        };
        out.push((WorkId::from_uuid(target_id), vector));
    }
    Ok(out)
}

pub(crate) async fn works_missing_embedding(
    conn: &Connection,
    namespace: &str,
    limit: u32,
    cursor: Option<&PageCursor>,
) -> StorageResult<Page<Work>> {
    let mut sql = String::from(MISSING_EMBEDDING);
    let mut params: Vec<Value> = vec![Value::Text(namespace.to_string())];
    if let Some(c) = cursor {
        let id = parse_missing_cursor(c, "embedding")?;
        sql.push_str(&format!(" AND w.id > ?{}", params.len() + 1));
        params.push(Value::Blob(id));
    }
    sql.push_str(" ORDER BY w.id ASC");
    let limit = limit.max(1) as i64;
    sql.push_str(&format!(" LIMIT {}", limit + 1));

    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut items: Vec<Work> = Vec::new();
    let mut ids: Vec<Vec<u8>> = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let id = row.get_value(0).map_err(map_turso)?;
        ids.push(col_blob(&id)?.to_vec());
        items.push(row_to_work(&row)?);
    }
    let next_cursor = if items.len() as i64 > limit {
        // Drop the look-ahead row; the cursor keys off the last row
        // the caller actually receives, not the extra one.
        items.pop();
        ids.pop();
        ids.last().map(|id| {
            let hex: String = id.iter().map(|b| format!("{:02x}", b)).collect();
            PageCursor(hex)
        })
    } else {
        None
    };
    Ok(Page { items, next_cursor })
}

/// Cursors are client-supplied: a UUID can't be encoded any other way
/// here, so anything that isn't exactly 32 hex chars is rejected
/// outright — silently dropping a bad cursor would re-serve page one.
pub(crate) fn parse_missing_cursor(c: &PageCursor, kind: &str) -> StorageResult<Vec<u8>> {
    let malformed = || StorageError::InvalidInput(format!("malformed {kind} cursor: {:?}", c.0));
    if c.0.len() != 32 || !c.0.is_ascii() {
        return Err(malformed());
    }
    (0..c.0.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&c.0[i..i + 2], 16).map_err(|_| malformed()))
        .collect()
}

fn emb_target_parts(target: &EmbeddingTarget) -> (&'static str, Uuid) {
    match target {
        EmbeddingTarget::Work(id) => ("work", id.into_uuid()),
        EmbeddingTarget::Edition(id) => ("edition", id.into_uuid()),
        EmbeddingTarget::MediaFile(id) => ("media_file", id.into_uuid()),
    }
}

fn push_search_filters(sql: &mut String, params: &mut Vec<Value>, filters: &SearchFilters) {
    if !filters.kinds.is_empty() {
        let placeholders = (0..filters.kinds.len())
            .map(|i| format!("?{}", params.len() + 1 + i))
            .collect::<Vec<_>>()
            .join(",");
        sql.push_str(&format!(" AND w.kind IN ({placeholders})"));
        params.extend(
            filters
                .kinds
                .iter()
                .map(|kind| Value::Text(crate::convert::work_kind_to_text(*kind).to_string())),
        );
    }
    // A library or year index can displace FTS or the credits tier's work-id seeks.
    if let Some(library) = filters.library_id {
        sql.push_str(&format!(" AND +w.library_id = ?{}", params.len() + 1));
        params.push(Value::Blob(uuid_to_blob(library.into_uuid())));
    }
    if let Some(year) = filters.year {
        sql.push_str(&format!(" AND +w.year = ?{}", params.len() + 1));
        params.push(Value::Integer(i64::from(year)));
    }
}

fn push_access_filter(
    sql: &mut String,
    params: &mut Vec<Value>,
    user: noflex_core::UserId,
    works: &str,
) {
    let p = params.len() + 1;
    sql.push_str(" AND ");
    sql.push_str(&crate::repo::restrictions::accessible_work_predicate(
        works, p,
    ));
    sql.push_str(" AND ");
    sql.push_str(&crate::repo::restrictions::outside_photo_libraries(works));
    params.push(Value::Blob(uuid_to_blob(user.into_uuid())));
}

fn decode_embedding(bytes: &[u8], dimensions: i64) -> Option<Vec<f32>> {
    let dimensions = usize::try_from(dimensions).ok()?;
    if dimensions.checked_mul(std::mem::size_of::<f32>())? != bytes.len() {
        return None;
    }
    let values: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect();
    values
        .iter()
        .all(|value| value.is_finite())
        .then_some(values)
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn encode_embedding(vector: &[f32]) -> Vec<u8> {
    vector
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// Cosine distance runs from 0, the same direction, to 2, opposite; as a
/// similarity from 1 down to 0 the RRF fuser needn't know the engine's scale.
fn cosine_similarity(distance: f64) -> f32 {
    (1.0 - distance / 2.0).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::{LexicalQuery, decode_embedding};

    #[test]
    fn lexical_queries_quote_every_word_and_keep_nothing_as_syntax() {
        let query = LexicalQuery::parse(r#"  title:"blade -run\ner  ( "#).unwrap();
        assert_eq!(
            query.names,
            r#"+"title:blade" +"-runner" +"(" "title:blade -runner (""#
        );
        assert_eq!(
            query.synopsis.as_deref(),
            Some(r#"+"title:blade" +"-runner" "title:blade -runner""#),
            "a word with no letter or digit has nothing to match in prose"
        );
        assert_eq!(LexicalQuery::parse(r#" " \ "#), None);
    }

    #[test]
    fn embedding_decoder_rejects_corrupt_shapes_and_values() {
        assert!(decode_embedding(&[0; 3], 1).is_none());
        assert!(decode_embedding(&[0; 4], 2).is_none());
        assert!(decode_embedding(&[0; 4], -1).is_none());
        assert!(decode_embedding(&f32::NAN.to_le_bytes(), 1).is_none());
    }

    #[test]
    fn embedding_decoder_reads_little_endian_values() {
        let bytes = [1.25_f32.to_le_bytes(), (-2.5_f32).to_le_bytes()].concat();
        assert_eq!(decode_embedding(&bytes, 2), Some(vec![1.25, -2.5]));
    }
}
