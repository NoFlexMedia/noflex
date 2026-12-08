// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{TagId, TagTarget, WorkId};
use noflex_storage::{
    domain::{ProviderTag, SourceTag, Tag, TagAssignment, TagMetadataMerge, TagSummary},
    error::{StorageError, StorageResult},
    query::{ItemPage, ListTagsQuery, Page, PageCursor},
};
use turso::{Connection, Value};
use uuid::Uuid;

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_blob_opt, col_int, col_real, col_text, parse_json, to_json,
        uuid_to_blob,
    },
    error::map_turso,
};

const UPSERT: &str = "INSERT INTO tags (id, namespace, slug, display, parent_id, metadata, sort_key) \
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
    ON CONFLICT(id) DO UPDATE SET \
        namespace = excluded.namespace, \
        slug = excluded.slug, \
        display = excluded.display, \
        parent_id = excluded.parent_id, \
        metadata = excluded.metadata, \
        sort_key = excluded.sort_key";

const GET_BY_ID: &str = "SELECT id, namespace, slug, display, parent_id, metadata \
    FROM tags WHERE id = ?1";

const GET_BY_SLUG: &str = "SELECT id, namespace, slug, display, parent_id, metadata \
    FROM tags WHERE namespace = ?1 AND slug = ?2";

const ASSIGN: &str = "INSERT INTO tag_assignments (tag_id, target_kind, target_id, weight, source, metadata) \
    VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
    ON CONFLICT(tag_id, target_kind, target_id) DO UPDATE SET \
        weight = excluded.weight, \
        source = excluded.source, \
        metadata = excluded.metadata";

const UNASSIGN: &str = "DELETE FROM tag_assignments \
    WHERE tag_id = ?1 AND target_kind = ?2 AND target_id = ?3";

const TAGS_FOR_TARGET: &str = "SELECT t.id, t.namespace, t.slug, t.display, t.parent_id, t.metadata \
    FROM tags t JOIN tag_assignments a ON a.tag_id = t.id \
    WHERE a.target_kind = ?1 AND a.target_id = ?2";

const ASSIGNMENTS_FOR_TARGET: &str = "SELECT t.id, t.namespace, t.slug, t.display, t.parent_id, t.metadata, \
    a.weight, a.source, a.metadata \
    FROM tags t JOIN tag_assignments a ON a.tag_id = t.id \
    WHERE a.target_kind = ?1 AND a.target_id = ?2";

const SEARCH_BY_TAGS: &str = "SELECT w.id FROM works w \
    WHERE w.id IN ( \
        SELECT target_id FROM tag_assignments \
        WHERE target_kind = 'work' AND tag_id = ?1 \
    ) \
    ORDER BY w.added_at DESC LIMIT ?2";

// The work count is a scalar subquery rather than a LEFT JOIN + GROUP
// BY: same zero-count rows, no grouping of the tag columns. `LOWER()`
// is selected alongside so the page cursor carries the exact
// case-folded key SQLite compared against (Rust's `to_lowercase` folds
// more than SQLite's ASCII-only `LOWER`).
const LIST: &str = "SELECT t.id, t.namespace, t.slug, t.display, t.parent_id, t.metadata, \
    (SELECT COUNT(*) FROM tag_assignments a \
        WHERE a.tag_id = t.id AND a.target_kind = 'work'), \
    LOWER(t.display) \
    FROM tags t";

/// Write `tag`, deriving its sort key; a book shelved under it moves when
/// that changes.
pub(crate) async fn upsert(conn: &Connection, tag: &Tag) -> StorageResult<TagId> {
    let sort_key = crate::repo::book_shelf::tag_sort_key(&tag.namespace, &tag.display);
    let previous = match conn
        .query(
            "SELECT sort_key FROM tags WHERE id = ?1",
            vec![Value::Blob(uuid_to_blob(tag.id.into_uuid()))],
        )
        .await
        .map_err(map_turso)?
        .next()
        .await
        .map_err(map_turso)?
    {
        Some(row) => Some(col_text(&row.get_value(0).map_err(map_turso)?)?.to_string()),
        None => None,
    };
    let params: Vec<Value> = vec![
        Value::Blob(uuid_to_blob(tag.id.into_uuid())),
        Value::Text(tag.namespace.clone()),
        Value::Text(tag.slug.clone()),
        Value::Text(tag.display.clone()),
        match tag.parent_id {
            Some(p) => Value::Blob(uuid_to_blob(p.into_uuid())),
            None => Value::Null,
        },
        Value::Text(to_json(&tag.metadata)?),
        Value::Text(sort_key.clone()),
    ];
    conn.execute(UPSERT, params).await.map_err(map_turso)?;
    if previous.is_some_and(|previous| previous != sort_key) {
        crate::repo::book_shelf::refresh_tag(conn, tag.id).await?;
    }
    Ok(tag.id)
}

pub(crate) async fn get_by_id(conn: &Connection, id: TagId) -> StorageResult<Option<Tag>> {
    let mut rows = conn
        .query(GET_BY_ID, vec![Value::Blob(uuid_to_blob(id.into_uuid()))])
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(row_to_tag(&row)?)),
        None => Ok(None),
    }
}

pub(crate) async fn get_by_slug(
    conn: &Connection,
    namespace: &str,
    slug: &str,
) -> StorageResult<Option<Tag>> {
    let mut rows = conn
        .query(
            GET_BY_SLUG,
            vec![
                Value::Text(namespace.to_string()),
                Value::Text(slug.to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(Some(row_to_tag(&row)?)),
        None => Ok(None),
    }
}

/// Assign `tag` to `target`, then reshelve it if it's a book.
pub(crate) async fn assign(
    conn: &Connection,
    tag: TagId,
    target: TagTarget,
    weight: f32,
    source: &str,
    metadata: &serde_json::Value,
) -> StorageResult<()> {
    assign_only(conn, tag, target, weight, source, metadata).await?;
    reshelve(conn, target).await
}

/// Remove `tag` from `target`, then reshelve it if it's a book.
pub(crate) async fn unassign(
    conn: &Connection,
    tag: TagId,
    target: TagTarget,
) -> StorageResult<()> {
    unassign_only(conn, tag, target).await?;
    reshelve(conn, target).await
}

/// Derive a work's shelf keys again after its tags changed; anything but a
/// work has none.
async fn reshelve(conn: &Connection, target: TagTarget) -> StorageResult<()> {
    match target {
        TagTarget::Work(work) => {
            crate::repo::book_shelf::refresh(conn, &uuid_to_blob(work.into_uuid())).await
        }
        TagTarget::Edition(_) | TagTarget::MediaFile(_) => Ok(()),
    }
}

/// [`assign`], leaving the caller to [`reshelve`] once it's done.
async fn assign_only(
    conn: &Connection,
    tag: TagId,
    target: TagTarget,
    weight: f32,
    source: &str,
    metadata: &serde_json::Value,
) -> StorageResult<()> {
    let (kind, id) = tag_target_parts(&target);
    let params: Vec<Value> = vec![
        Value::Blob(uuid_to_blob(tag.into_uuid())),
        Value::Text(kind.to_string()),
        Value::Blob(uuid_to_blob(id)),
        Value::Real(weight as f64),
        Value::Text(source.to_string()),
        Value::Text(to_json(metadata)?),
    ];
    conn.execute(ASSIGN, params).await.map_err(map_turso)?;
    Ok(())
}

async fn unassign_only(conn: &Connection, tag: TagId, target: TagTarget) -> StorageResult<()> {
    let (kind, id) = tag_target_parts(&target);
    let params: Vec<Value> = vec![
        Value::Blob(uuid_to_blob(tag.into_uuid())),
        Value::Text(kind.to_string()),
        Value::Blob(uuid_to_blob(id)),
    ];
    conn.execute(UNASSIGN, params).await.map_err(map_turso)?;
    Ok(())
}

/// [`Storage::replace_provider_tags`](noflex_storage::Storage::replace_provider_tags)
/// on an open transaction. Losing the race to create a tag fails with
/// [`StorageError::Transient`], so the transaction reruns and finds it.
pub(crate) async fn replace_provider_tags(
    conn: &Connection,
    target: TagTarget,
    source: &str,
    tags: &[ProviderTag],
    merge: TagMetadataMerge,
) -> StorageResult<Vec<TagId>> {
    let mut namespaces: Vec<&str> = tags.iter().map(|t| t.namespace.as_str()).collect();
    namespaces.sort_unstable();
    namespaces.dedup();
    for assignment in assignments_for_target(conn, target).await? {
        if assignment.source.starts_with("provider:")
            && namespaces.contains(&assignment.tag.namespace.as_str())
        {
            unassign_only(conn, assignment.tag.id, target).await?;
        }
    }
    let mut ids = Vec::with_capacity(tags.len());
    for wanted in tags {
        let id = match get_by_slug(conn, &wanted.namespace, &wanted.slug).await? {
            Some(mut tag) => {
                if let Some(merged) = merge(&tag.metadata.0, &wanted.metadata) {
                    tag.metadata.0 = merged;
                    upsert(conn, &tag).await?;
                }
                tag.id
            }
            None => {
                let tag = Tag {
                    id: TagId::new(),
                    namespace: wanted.namespace.clone(),
                    parent_id: None,
                    slug: wanted.slug.clone(),
                    display: wanted.display.clone(),
                    metadata: wanted.metadata.clone().into(),
                };
                // The id is new, so the one constraint it can break is
                // (namespace, slug): another writer created the tag first.
                upsert(conn, &tag).await.map_err(|error| match error {
                    StorageError::Constraint(reason) => StorageError::Transient(reason),
                    other => other,
                })?
            }
        };
        assign_only(conn, id, target, 1.0, source, &wanted.assignment).await?;
        ids.push(id);
    }
    reshelve(conn, target).await?;
    Ok(ids)
}

pub(crate) async fn tags_for_target(
    conn: &Connection,
    target: TagTarget,
) -> StorageResult<Vec<Tag>> {
    let (kind, id) = tag_target_parts(&target);
    let mut rows = conn
        .query(
            TAGS_FOR_TARGET,
            vec![Value::Text(kind.to_string()), Value::Blob(uuid_to_blob(id))],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_tag(&row)?);
    }
    Ok(out)
}

pub(crate) async fn assignments_for_target(
    conn: &Connection,
    target: TagTarget,
) -> StorageResult<Vec<TagAssignment>> {
    let (kind, id) = tag_target_parts(&target);
    let mut rows = conn
        .query(
            ASSIGNMENTS_FOR_TARGET,
            vec![Value::Text(kind.to_string()), Value::Blob(uuid_to_blob(id))],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let weight = row.get_value(6).map_err(map_turso)?;
        let source = row.get_value(7).map_err(map_turso)?;
        let metadata = row.get_value(8).map_err(map_turso)?;
        out.push(TagAssignment {
            tag: row_to_tag(&row)?,
            weight: col_real(&weight)?,
            source: col_text(&source)?.to_string(),
            metadata: parse_json(col_text(&metadata)?)?,
        });
    }
    Ok(out)
}

pub(crate) async fn list(
    conn: &Connection,
    q: &ListTagsQuery,
) -> StorageResult<ItemPage<TagSummary>> {
    let mut sql = String::from(LIST);
    // Places and labels name what's in someone's photos; they're read only
    // through their own library.
    let mut where_clauses: Vec<String> = vec![format!(
        "t.namespace NOT IN ({})",
        noflex_storage::photo_intelligence::PHOTO_TAG_NAMESPACES
            .iter()
            .map(|namespace| format!("'{namespace}'"))
            .collect::<Vec<_>>()
            .join(", ")
    )];
    let mut params: Vec<Value> = Vec::new();

    if !q.namespaces.is_empty() {
        let placeholders: Vec<String> = q
            .namespaces
            .iter()
            .enumerate()
            .map(|(i, _)| format!("?{}", params.len() + 1 + i))
            .collect();
        for ns in &q.namespaces {
            params.push(Value::Text(ns.clone()));
        }
        where_clauses.push(format!("t.namespace IN ({})", placeholders.join(",")));
    }
    if let Some(cursor) = &q.cursor {
        let (display, id) = parse_list_cursor(cursor)?;
        where_clauses.push(format!(
            "(LOWER(t.display), t.id) > (?{}, ?{})",
            params.len() + 1,
            params.len() + 2
        ));
        params.push(Value::Text(display));
        params.push(Value::Blob(id));
    }

    if !where_clauses.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&where_clauses.join(" AND "));
    }
    sql.push_str(" ORDER BY LOWER(t.display) ASC, t.id ASC");

    let limit = q.limit.max(1) as i64;
    sql.push_str(&format!(" LIMIT {}", limit + 1));

    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut rows_out: Vec<(String, TagSummary)> = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let count = row.get_value(6).map_err(map_turso)?;
        let lowered = row.get_value(7).map_err(map_turso)?;
        let tag = row_to_tag(&row)?;
        rows_out.push((
            col_text(&lowered)?.to_string(),
            TagSummary {
                tag,
                work_count: col_int(&count)? as u32,
            },
        ));
    }
    let page = ItemPage::from_lookahead(rows_out, limit as u32, |(display, summary)| {
        let hex: String = uuid_to_blob(summary.tag.id.into_uuid())
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect();
        PageCursor(format!("{display}|{hex}"))
    });
    Ok(page.map(|(_, summary)| summary))
}

/// Cursors are client-supplied: anything that isn't
/// `<lowered display>|<32 hex chars>` is rejected outright, because
/// silently dropping a bad cursor would re-serve page one.
fn parse_list_cursor(c: &PageCursor) -> StorageResult<(String, Vec<u8>)> {
    let malformed = || StorageError::InvalidInput(format!("malformed tag cursor: {:?}", c.0));
    // `rsplit_once` — a `|` inside the display name must not split the key.
    let (display, hex) = c.0.rsplit_once('|').ok_or_else(malformed)?;
    if hex.len() != 32 || !hex.is_ascii() {
        return Err(malformed());
    }
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| malformed()))
        .collect::<StorageResult<Vec<u8>>>()?;
    Ok((display.to_string(), bytes))
}

pub(crate) async fn search_works(
    conn: &Connection,
    tag: TagId,
    limit: u32,
) -> StorageResult<Page<Uuid>> {
    let mut rows = conn
        .query(
            SEARCH_BY_TAGS,
            vec![
                Value::Blob(uuid_to_blob(tag.into_uuid())),
                Value::Integer(limit as i64),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut items = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let id = row.get_value(0).map_err(map_turso)?;
        items.push(blob_to_uuid(col_blob(&id)?)?);
    }
    Ok(Page {
        items,
        next_cursor: None,
    })
}

const SOURCE_TAGS_IN_NAMESPACE: &str = "SELECT a.tag_id FROM tag_assignments a \
    JOIN tags t ON t.id = a.tag_id \
    WHERE a.target_kind = 'work' AND a.target_id = ?1 AND a.source = ?2 AND t.namespace = ?3";

const WORK_EXISTS: &str = "SELECT 1 FROM works WHERE id = ?1";

const SOURCE_TAG_IDS: &str = "SELECT DISTINCT tag_id FROM tag_assignments WHERE source = ?1";

const DELETE_SOURCE_ASSIGNMENTS: &str = "DELETE FROM tag_assignments WHERE source = ?1";

const DELETE_UNUSED_TAG: &str = "DELETE FROM tags WHERE id = ?1 \
    AND NOT EXISTS (SELECT 1 FROM tag_assignments WHERE tag_id = ?1)";

async fn tag_ids(conn: &Connection, sql: &str, params: Vec<Value>) -> StorageResult<Vec<TagId>> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        ids.push(TagId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?));
    }
    Ok(ids)
}

pub(crate) async fn set_source_tags(
    conn: &Connection,
    work: WorkId,
    namespace: &str,
    source: &str,
    tags: &[SourceTag],
) -> StorageResult<()> {
    let work_blob = Value::Blob(uuid_to_blob(work.into_uuid()));
    let mut exists = conn
        .query(WORK_EXISTS, vec![work_blob.clone()])
        .await
        .map_err(map_turso)?;
    if exists.next().await.map_err(map_turso)?.is_none() {
        return Err(StorageError::NotFound);
    }
    let target = TagTarget::Work(work);
    let mut wanted: Vec<(TagId, f32)> = Vec::with_capacity(tags.len());
    for draft in tags {
        let tag = match get_by_slug(conn, namespace, &draft.slug).await? {
            Some(tag) if tag.display == draft.display => tag,
            Some(mut tag) => {
                tag.display = draft.display.clone();
                upsert(conn, &tag).await?;
                tag
            }
            None => {
                let tag = Tag {
                    id: TagId::new(),
                    namespace: namespace.to_string(),
                    slug: draft.slug.clone(),
                    display: draft.display.clone(),
                    parent_id: None,
                    metadata: parse_json("{}")?,
                };
                upsert(conn, &tag).await?;
                tag
            }
        };
        if !wanted.iter().any(|(id, _)| *id == tag.id) {
            wanted.push((tag.id, draft.weight));
        }
    }
    let held = tag_ids(
        conn,
        SOURCE_TAGS_IN_NAMESPACE,
        vec![
            work_blob,
            Value::Text(source.to_string()),
            Value::Text(namespace.to_string()),
        ],
    )
    .await?;
    for id in held {
        if !wanted.iter().any(|(wanted, _)| *wanted == id) {
            unassign_only(conn, id, target).await?;
        }
    }
    for (id, weight) in wanted {
        assign_only(conn, id, target, weight, source, &serde_json::json!({})).await?;
    }
    reshelve(conn, target).await
}

/// Delete `source`'s assignments, then whichever of their tags nothing else
/// holds. Returns how many assignments went.
pub(crate) async fn remove_source(conn: &Connection, source: &str) -> StorageResult<u64> {
    let books = crate::repo::book_shelf::books_tagged_by(conn, source).await?;
    let source = Value::Text(source.to_string());
    let ids = tag_ids(conn, SOURCE_TAG_IDS, vec![source.clone()]).await?;
    let removed = conn
        .execute(DELETE_SOURCE_ASSIGNMENTS, vec![source])
        .await
        .map_err(map_turso)?;
    for id in ids {
        conn.execute(
            DELETE_UNUSED_TAG,
            vec![Value::Blob(uuid_to_blob(id.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    }
    for book in books {
        crate::repo::book_shelf::refresh(conn, &book).await?;
    }
    Ok(removed)
}

fn tag_target_parts(target: &TagTarget) -> (&'static str, Uuid) {
    match target {
        TagTarget::Work(id) => ("work", id.into_uuid()),
        TagTarget::Edition(id) => ("edition", id.into_uuid()),
        TagTarget::MediaFile(id) => ("media_file", id.into_uuid()),
    }
}

pub(crate) fn row_to_tag(row: &turso::Row) -> StorageResult<Tag> {
    let id = row.get_value(0).map_err(map_turso)?;
    let namespace = row.get_value(1).map_err(map_turso)?;
    let slug = row.get_value(2).map_err(map_turso)?;
    let display = row.get_value(3).map_err(map_turso)?;
    let parent_id = row.get_value(4).map_err(map_turso)?;
    let metadata = row.get_value(5).map_err(map_turso)?;

    let parent = col_blob_opt(&parent_id)?
        .map(|b| blob_to_uuid(&b).map(TagId::from_uuid))
        .transpose()?;

    Ok(Tag {
        id: TagId::from_uuid(blob_to_uuid(col_blob(&id)?)?),
        namespace: col_text(&namespace)?.to_string(),
        slug: col_text(&slug)?.to_string(),
        display: col_text(&display)?.to_string(),
        parent_id: parent,
        metadata: parse_json(col_text(&metadata)?)?,
    })
}
