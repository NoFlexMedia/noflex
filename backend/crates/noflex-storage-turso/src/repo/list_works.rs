// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::{HashMap, HashSet};

use noflex_core::{TagId, UserId, WorkId, WorkKind};
use noflex_storage::{
    domain::{ContentCategory, ContentCategoryCount, Work, WorkFeatures},
    error::StorageResult,
    query::{ItemPage, ListWorksQuery, PageCursor, SortOrder, WorkSection},
};
use turso::{Connection, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_int_opt, col_real_opt, col_text, dt_to_text,
        text_to_dt, text_to_work_kind, uuid_to_blob,
    },
    error::map_turso,
    repo::{restrictions::outside_photo_libraries, work_filters, works::row_to_work},
};

pub(crate) const SELECT_BASE: &str = "SELECT id, kind, parent_id, library_id, title, sort_title, \
    year, release_date, overview, external_ids_json, index_number, index_end, \
    parent_index, metadata_status, added_at, updated_at, tagline, original_title, \
    community_rating, locked_fields_json, metadata_provider, scan_key FROM works";

/// Whether a row of `works` is anime: its library says so, or its library
/// defers to per-work tags and it carries the anime tag. The tag values match
/// `ANIME_TAG_SLUG` and `CATEGORY_TAG_NAMESPACE`.
const IS_ANIME: &str = "(library_id IN (SELECT id FROM libraries \
        WHERE config_content_category = 'ANIME') \
    OR (library_id IN (SELECT id FROM libraries WHERE config_content_category = 'AUTO') \
        AND EXISTS (SELECT 1 FROM tag_assignments ta JOIN tags t ON t.id = ta.tag_id \
            WHERE ta.target_kind = 'work' AND ta.target_id = works.id \
                AND t.namespace = 'category' AND t.slug = 'anime')))";

/// Index of the extra sort-key column appended for title, author and
/// series sorts; `row_to_work` reads fixed indices 0..21, so it rides
/// along unused.
const KEY_COL: usize = 22;

pub(crate) async fn list(conn: &Connection, q: &ListWorksQuery) -> StorageResult<ItemPage<Work>> {
    // A cursor carries the key exactly as stored, selected alongside and
    // read back at KEY_COL rather than derived again here.
    let key_column = match q.sort {
        SortOrder::TitleAsc | SortOrder::TitleDesc => Some("title_key"),
        SortOrder::AuthorAsc => Some("author_key"),
        SortOrder::SeriesAsc => Some("series_key"),
        _ => None,
    };
    let mut sql = String::from(SELECT_BASE);
    if let Some(column) = key_column {
        sql.insert_str(
            SELECT_BASE.len() - " FROM works".len(),
            &format!(", {column}"),
        );
    }
    // A shelf reads down its key's index, past every non-book's null, and
    // stops with the page; any other index would sort the whole library.
    match q.sort {
        SortOrder::AuthorAsc => sql.push_str(" INDEXED BY works_author_shelf"),
        SortOrder::SeriesAsc => sql.push_str(" INDEXED BY works_series_shelf"),
        _ => {}
    }
    let mut where_clauses: Vec<String> = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    match q.sort {
        SortOrder::AuthorAsc => where_clauses.push("author_key >= ''".to_string()),
        SortOrder::SeriesAsc => where_clauses.push("series_key >= ''".to_string()),
        _ => {}
    }

    let matcher = push_conditions(conn, q, &mut where_clauses, &mut params).await?;
    if let Some(cursor) = &q.cursor
        && let Some(keyset) = parse_cursor(cursor, q.sort)
    {
        push_cursor_clause(&mut where_clauses, &mut params, q.sort, keyset);
    }

    if !where_clauses.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&where_clauses.join(" AND "));
    }
    sql.push_str(order_by_clause(q.sort));

    let limit = q.limit.max(1) as i64;
    // With rules, the page is however far down the listing it takes to fill it.
    if matcher.is_none() {
        sql.push_str(&format!(" LIMIT {}", limit + 1));
    }

    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut items: Vec<Work> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        if let Some(matcher) = &matcher {
            if items.len() as i64 > limit {
                break;
            }
            let id = row.get_value(0).map_err(map_turso)?;
            if !matcher.matches(col_blob(&id)?) {
                continue;
            }
        }
        if key_column.is_some() {
            let key = row.get_value(KEY_COL).map_err(map_turso)?;
            keys.push(col_text(&key)?.to_string());
        }
        items.push(row_to_work(&row)?);
    }
    let has_more = items.len() as i64 > limit;
    if has_more {
        // Drop the look-ahead row; cursors key off rows the caller
        // actually receives, not the extra one.
        items.pop();
        keys.pop();
    }
    let item_cursors = items
        .iter()
        .enumerate()
        .map(|(i, work)| {
            let key: Option<String> = match q.sort {
                SortOrder::DateAddedDesc | SortOrder::DateAddedAsc => {
                    Some(dt_to_text(work.added_at)?)
                }
                SortOrder::TitleAsc
                | SortOrder::TitleDesc
                | SortOrder::AuthorAsc
                | SortOrder::SeriesAsc => keys.get(i).cloned(),
                SortOrder::YearAsc | SortOrder::YearDesc => work.year.map(|y| y.to_string()),
                SortOrder::DateReleasedDesc => work.release_date.clone(),
                SortOrder::IndexAsc => Some(format!(
                    "{}.{}",
                    work.parent_index.unwrap_or(0),
                    work.index_number.unwrap_or(0)
                )),
                SortOrder::Random => None,
            };
            Ok(mint_cursor(q.sort, key.as_deref(), work.id))
        })
        .collect::<StorageResult<Vec<_>>>()?;
    Ok(ItemPage {
        end_cursor: item_cursors.last().cloned(),
        items,
        item_cursors,
        // A random page has no stable order to keyset against: it never
        // honors an incoming cursor, so it never promises a next page.
        has_next: has_more && q.sort != SortOrder::Random,
    })
}

/// `q`'s listing divided into sections in its order (see [`WorkSection`]),
/// read from the order's key alone. Each section starts after the cursor
/// `list` mints for the work before it, so a page asked from there begins
/// with its first work.
pub(crate) async fn sections(
    conn: &Connection,
    q: &ListWorksQuery,
) -> StorageResult<Vec<WorkSection>> {
    let key_column = match q.sort {
        SortOrder::TitleAsc | SortOrder::TitleDesc => "title_key",
        SortOrder::YearAsc | SortOrder::YearDesc => "year",
        SortOrder::DateReleasedDesc => "release_date",
        _ => return Ok(Vec::new()),
    };
    let mut where_clauses: Vec<String> = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    let matcher = push_conditions(conn, q, &mut where_clauses, &mut params).await?;
    let mut sql = format!("SELECT id, {key_column} FROM works");
    if !where_clauses.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&where_clauses.join(" AND "));
    }
    sql.push_str(order_by_clause(q.sort));
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut sections: Vec<WorkSection> = Vec::new();
    // Minted only where a section starts: most rows never need one.
    let mut previous: Option<(Option<String>, WorkId)> = None;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let id = row.get_value(0).map_err(map_turso)?;
        let id = col_blob(&id)?;
        if matcher.as_ref().is_some_and(|matcher| !matcher.matches(id)) {
            continue;
        }
        let id = WorkId::from_uuid(blob_to_uuid(id)?);
        let key = match row.get_value(1).map_err(map_turso)? {
            Value::Null => None,
            Value::Integer(year) => Some(year.to_string()),
            value => Some(col_text(&value)?.to_string()),
        };
        let section = section_key(q.sort, key.as_deref());
        match sections.last_mut() {
            Some(current) if current.key == section => current.count += 1,
            _ => sections.push(WorkSection {
                key: section,
                count: 1,
                after: previous
                    .as_ref()
                    .map(|(key, id)| mint_cursor(q.sort, key.as_deref(), *id)),
            }),
        }
        previous = Some((key, id));
    }
    Ok(sections)
}

/// The [`WorkSection::key`] of a work whose sort key is `key`. Title keys
/// are folded to lower case, so their order keeps each section in one run.
fn section_key(sort: SortOrder, key: Option<&str>) -> String {
    match sort {
        SortOrder::TitleAsc | SortOrder::TitleDesc => {
            match key.and_then(|key| key.chars().next()) {
                Some(letter @ 'a'..='z') => letter.to_ascii_uppercase().to_string(),
                Some(other) if other > 'z' => "…".to_string(),
                _ => "#".to_string(),
            }
        }
        // A year, or a release date that starts with one.
        _ => key
            .and_then(|key| key.get(..4).unwrap_or(key).parse::<i32>().ok())
            .map(|year| (year.div_euclid(10) * 10).to_string())
            .unwrap_or_default(),
    }
}

/// Narrows `works` to what `q` selects, but for its cursor and anything its
/// order adds. Rules SQL can't say come back as a matcher each row's id must
/// pass.
async fn push_conditions(
    conn: &Connection,
    q: &ListWorksQuery,
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
) -> StorageResult<Option<work_filters::Matcher>> {
    let matcher = match &q.rules {
        Some(rules) => work_filters::compile(conn, rules, q.viewer).await?,
        None => None,
    };
    if let Some(user) = q.access_user_id {
        push_access_filter(clauses, params, user);
    }
    match q.library {
        Some(lib) => {
            clauses.push(format!("library_id = ?{}", params.len() + 1));
            params.push(Value::Blob(uuid_to_blob(lib.into_uuid())));
        }
        None => clauses.push(outside_photo_libraries("works")),
    }
    if let Some(category) = q.category {
        push_category(clauses, params, category, &q.kinds);
    }
    if let Some(parent) = q.parent {
        clauses.push(format!("parent_id = ?{}", params.len() + 1));
        params.push(Value::Blob(uuid_to_blob(parent.into_uuid())));
    }
    if let Some(tag) = q.tag {
        clauses.push(format!(
            "EXISTS (SELECT 1 FROM tag_assignments WHERE tag_id = ?{} \
             AND target_kind = 'work' AND target_id = works.id)",
            params.len() + 1
        ));
        params.push(Value::Blob(uuid_to_blob(tag.into_uuid())));
    }
    push_kind_filter(clauses, params, &q.kinds);
    if !q.exclude_kinds.is_empty() {
        let placeholders: Vec<String> = (0..q.exclude_kinds.len())
            .map(|i| format!("?{}", params.len() + 1 + i))
            .collect();
        params.extend(
            q.exclude_kinds
                .iter()
                .map(|k| Value::Text(crate::convert::work_kind_to_text(*k).to_string())),
        );
        clauses.push(format!("kind NOT IN ({})", placeholders.join(",")));
    }
    if let Some(within) = &q.within {
        if within.is_empty() {
            clauses.push("0".to_string());
        } else {
            let placeholders: Vec<String> = (0..within.len())
                .map(|i| format!("?{}", params.len() + 1 + i))
                .collect();
            params.extend(
                within
                    .iter()
                    .map(|id| Value::Blob(uuid_to_blob(id.into_uuid()))),
            );
            clauses.push(format!("id IN ({})", placeholders.join(",")));
        }
    }
    if let Some(ymin) = q.year_min {
        clauses.push(format!("year >= ?{}", params.len() + 1));
        params.push(Value::Integer(ymin as i64));
    }
    if let Some(ymax) = q.year_max {
        clauses.push(format!("year <= ?{}", params.len() + 1));
        params.push(Value::Integer(ymax as i64));
    }
    if let Some(user) = q.favorite_for {
        clauses.push(format!(
            "id IN (SELECT target_id FROM user_data WHERE user_id = ?{} AND target_kind = 'work' AND favorite = 1)",
            params.len() + 1
        ));
        params.push(Value::Blob(uuid_to_blob(user.into_uuid())));
    }
    if let Some(watched) = q.watched {
        // NOT IN covers works with no user_data row and progress-only
        // rows alike: both count as unwatched.
        let op = if watched.watched { "IN" } else { "NOT IN" };
        clauses.push(format!(
            "id {op} (SELECT target_id FROM user_data WHERE user_id = ?{} AND target_kind = 'work' AND played = 1)",
            params.len() + 1
        ));
        params.push(Value::Blob(uuid_to_blob(watched.user_id.into_uuid())));
    }
    if let Some(rmin) = q.rating_min {
        // `NULL >= x` is never true, so unrated works drop out on their own.
        clauses.push(format!("community_rating >= ?{}", params.len() + 1));
        params.push(Value::Real(rmin));
    }
    if let Some(rmax) = q.rating_max {
        clauses.push(format!("community_rating <= ?{}", params.len() + 1));
        params.push(Value::Real(rmax));
    }
    if let Some(after) = q.added_after {
        clauses.push(format!("added_at >= ?{}", params.len() + 1));
        params.push(Value::Text(dt_to_text(after)?));
    }
    if let Some(before) = q.added_before {
        clauses.push(format!("added_at <= ?{}", params.len() + 1));
        params.push(Value::Text(dt_to_text(before)?));
    }
    if let Some(has) = q.has_children {
        let not = if has { "" } else { "NOT " };
        clauses.push(format!(
            "{not}EXISTS (SELECT 1 FROM works c WHERE c.parent_id = works.id)"
        ));
    }
    if !q.recursive && q.parent.is_none() {
        clauses.push("parent_id IS NULL".to_string());
    }
    Ok(matcher)
}

pub(crate) fn push_kind_filter(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    kinds: &[WorkKind],
) {
    if kinds.is_empty() {
        return;
    }
    let placeholders: Vec<String> = kinds
        .iter()
        .enumerate()
        .map(|(i, _)| format!("?{}", params.len() + 1 + i))
        .collect();
    for k in kinds {
        params.push(Value::Text(
            crate::convert::work_kind_to_text(*k).to_string(),
        ));
    }
    clauses.push(format!("kind IN ({})", placeholders.join(",")));
}

pub(crate) fn push_category_filter(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    category: ContentCategory,
) {
    clauses.push("parent_id IS NULL".to_string());
    push_category_scope(clauses, params, category, category.kinds());
}

/// A season or episode belongs to the category of its series, which is
/// where the anime tag lives.
pub(crate) fn push_root_category(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    category: ContentCategory,
) {
    let mut root = Vec::new();
    push_category_filter(&mut root, params, category);
    clauses.push(format!(
        "works.root_id IN (SELECT id FROM works WHERE {})",
        root.join(" AND ")
    ));
}

/// `category`'s top level, or where `kinds` names kinds the category holds
/// (Music's albums and tracks beneath its artists), its works of those
/// kinds at any depth.
pub(crate) fn push_category(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    category: ContentCategory,
    kinds: &[WorkKind],
) {
    if matches!(category, ContentCategory::Shows | ContentCategory::Anime)
        && kinds
            .iter()
            .any(|kind| matches!(kind, WorkKind::Season | WorkKind::Episode))
    {
        push_root_category(clauses, params, category);
        push_kind_filter(clauses, params, kinds);
        return;
    }
    let nested: Vec<WorkKind> = kinds
        .iter()
        .copied()
        .filter(|kind| category.kinds().contains(kind))
        .collect();
    if nested.is_empty() {
        push_category_filter(clauses, params, category);
    } else {
        push_category_scope(clauses, params, category, &nested);
    }
}

/// `category`'s works of `kinds` at any depth: an album or a track of
/// Music, rather than its top-level artists alone.
fn push_category_scope(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    category: ContentCategory,
    kinds: &[WorkKind],
) {
    clauses.push(outside_photo_libraries("works"));
    push_kind_filter(clauses, params, kinds);
    match category {
        ContentCategory::Anime => clauses.push(IS_ANIME.to_string()),
        ContentCategory::Movies | ContentCategory::Shows => {
            clauses.push(format!("NOT ({IS_ANIME})"));
        }
        ContentCategory::Music
        | ContentCategory::Audiobooks
        | ContentCategory::Books
        | ContentCategory::Photos => {}
    }
}

pub(crate) async fn content_category_counts(
    conn: &Connection,
    access_user_id: Option<UserId>,
) -> StorageResult<Vec<ContentCategoryCount>> {
    let mut out = Vec::new();
    for category in ContentCategory::ALL {
        let mut clauses = Vec::new();
        let mut params = Vec::new();
        if let Some(user) = access_user_id {
            push_access_filter(&mut clauses, &mut params, user);
        }
        push_category_filter(&mut clauses, &mut params, category);
        let sql = format!("SELECT COUNT(*) FROM works WHERE {}", clauses.join(" AND "));
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        let count = match rows.next().await.map_err(map_turso)? {
            Some(row) => col_int(&row.get_value(0).map_err(map_turso)?)?,
            None => 0,
        };
        if count > 0 {
            out.push(ContentCategoryCount {
                category,
                work_count: count as u64,
            });
        }
    }
    Ok(out)
}

pub(crate) async fn category_work_ids(
    conn: &Connection,
    category: ContentCategory,
    access_user_id: Option<UserId>,
) -> StorageResult<Vec<WorkId>> {
    let mut clauses = Vec::new();
    let mut params = Vec::new();
    if let Some(user) = access_user_id {
        push_access_filter(&mut clauses, &mut params, user);
    }
    push_category_filter(&mut clauses, &mut params, category);
    let sql = format!("SELECT id FROM works WHERE {}", clauses.join(" AND "));
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?));
    }
    Ok(out)
}

pub(crate) async fn work_features(
    conn: &Connection,
    kinds: &[WorkKind],
    tag_namespaces: &[&str],
    access_user_id: Option<UserId>,
) -> StorageResult<Vec<WorkFeatures>> {
    let mut clauses = vec![
        "parent_id IS NULL".to_string(),
        outside_photo_libraries("works"),
    ];
    let mut params = Vec::new();
    if let Some(user) = access_user_id {
        push_access_filter(&mut clauses, &mut params, user);
    }
    push_kind_filter(&mut clauses, &mut params, kinds);
    // Runtimes come from a second, grouped read: as a correlated subquery
    // here, Turso can materialize it unindexed and scan every edition for
    // every work, depending on the order of the filters (1.3 s for ~1k works).
    let sql = format!(
        "SELECT id, kind, year, community_rating, added_at FROM works WHERE {}",
        clauses.join(" AND ")
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    let mut positions: HashMap<WorkId, usize> = HashMap::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let work = WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?);
        positions.insert(work, out.len());
        out.push(WorkFeatures {
            work,
            kind: text_to_work_kind(col_text(&row.get_value(1).map_err(map_turso)?)?)?,
            year: col_int_opt(&row.get_value(2).map_err(map_turso)?)?.map(|year| year as i32),
            community_rating: col_real_opt(&row.get_value(3).map_err(map_turso)?)?,
            added_at: text_to_dt(col_text(&row.get_value(4).map_err(map_turso)?)?)?,
            runtime_ms: None,
            tags: Vec::new(),
        });
    }
    let mut rows = conn
        .query(
            "SELECT e.work_id, MAX(e.runtime_ms) FROM editions e \
             JOIN works w ON w.id = e.work_id \
             WHERE w.parent_id IS NULL AND e.runtime_ms IS NOT NULL GROUP BY e.work_id",
            (),
        )
        .await
        .map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let work = WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?);
        if let Some(position) = positions.get(&work) {
            out[*position].runtime_ms = col_int_opt(&row.get_value(1).map_err(map_turso)?)?;
        }
    }
    if tag_namespaces.is_empty() {
        return Ok(out);
    }
    let placeholders = (1..=tag_namespaces.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut rows = conn
        .query(
            &format!("SELECT id FROM tags WHERE namespace IN ({placeholders})"),
            tag_namespaces
                .iter()
                .map(|namespace| Value::Text((*namespace).to_string()))
                .collect::<Vec<_>>(),
        )
        .await
        .map_err(map_turso)?;
    let mut wanted = HashSet::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        wanted.insert(col_blob(&row.get_value(0).map_err(map_turso)?)?.to_vec());
    }
    // Reads the assignments of the top-level works alone, not every episode's
    // credits, and keeps the namespaces in Rust: probing a list of every
    // person's tag for each row took three times as long (130k assignments).
    let mut clauses = vec!["w.parent_id IS NULL".to_string()];
    let mut params = Vec::new();
    push_kind_filter(&mut clauses, &mut params, kinds);
    let sql = format!(
        "SELECT ta.target_id, ta.tag_id FROM works w CROSS JOIN tag_assignments ta \
         WHERE {} AND ta.target_kind = 'work' AND ta.target_id = w.id",
        clauses.join(" AND ")
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let tag = row.get_value(1).map_err(map_turso)?;
        if !wanted.contains(col_blob(&tag)?) {
            continue;
        }
        let work = WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?);
        if let Some(position) = positions.get(&work) {
            out[*position]
                .tags
                .push(TagId::from_uuid(blob_to_uuid(col_blob(&tag)?)?));
        }
    }
    Ok(out)
}

pub(crate) fn push_access_filter(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    user: noflex_core::UserId,
) {
    let p = params.len() + 1;
    clauses.push(crate::repo::restrictions::accessible_work_predicate(
        "works", p,
    ));
    params.push(Value::Blob(uuid_to_blob(user.into_uuid())));
}

fn order_by_clause(sort: SortOrder) -> &'static str {
    match sort {
        SortOrder::DateAddedDesc => " ORDER BY added_at DESC, id DESC",
        SortOrder::DateAddedAsc => " ORDER BY added_at ASC, id ASC",
        SortOrder::TitleAsc => " ORDER BY title_key ASC, id ASC",
        SortOrder::TitleDesc => " ORDER BY title_key DESC, id DESC",
        SortOrder::YearDesc => " ORDER BY year DESC, id DESC",
        SortOrder::YearAsc => " ORDER BY year ASC, id ASC",
        SortOrder::DateReleasedDesc => " ORDER BY release_date DESC, id DESC",
        SortOrder::Random => " ORDER BY RANDOM()",
        SortOrder::AuthorAsc => " ORDER BY author_key ASC, id ASC",
        SortOrder::SeriesAsc => " ORDER BY series_key ASC, id ASC",
        SortOrder::IndexAsc => " ORDER BY ifnull(parent_index, 0), ifnull(index_number, 0), id",
    }
}

/// One character identifying the sort a cursor was minted for; a
/// cursor whose tag doesn't match the requested sort is ignored.
fn sort_tag(sort: SortOrder) -> Option<&'static str> {
    match sort {
        SortOrder::DateAddedDesc | SortOrder::DateAddedAsc => Some("a"),
        SortOrder::TitleAsc | SortOrder::TitleDesc => Some("t"),
        SortOrder::YearAsc | SortOrder::YearDesc => Some("y"),
        SortOrder::DateReleasedDesc => Some("r"),
        SortOrder::Random => None,
        SortOrder::AuthorAsc => Some("w"),
        SortOrder::SeriesAsc => Some("s"),
        SortOrder::IndexAsc => Some("i"),
    }
}

/// The sort-key half of a cursor, already decoded. `Null` is only
/// produced/consumed by the nullable sorts (year, release_date).
enum CursorKey {
    Text(String),
    Int(i64),
    /// Disc and track, or season and episode.
    Pair(i64, i64),
    Null,
}

struct Keyset {
    key: CursorKey,
    id: [u8; 16],
}

fn mint_cursor(sort: SortOrder, key: Option<&str>, id: WorkId) -> PageCursor {
    let tag = sort_tag(sort).unwrap_or("-");
    let hexkey = match key {
        Some(k) => k.bytes().map(|b| format!("{b:02x}")).collect::<String>(),
        None => "-".to_string(),
    };
    let hexid: String = uuid_to_blob(id.into_uuid())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    PageCursor(format!("{tag}:{hexkey}|{hexid}"))
}

/// Cursors are client-supplied and lenient: anything malformed, or
/// tagged for a different sort than the request asks for, is treated
/// as "no cursor" — a client that switches sort mid-pagination gets a
/// fresh first page rather than an error.
fn parse_cursor(c: &PageCursor, sort: SortOrder) -> Option<Keyset> {
    let tag = sort_tag(sort)?;
    let rest = c.0.strip_prefix(tag)?.strip_prefix(':')?;
    // `rsplit_once` — a `|` must never split the key half.
    let (hexkey, hexid) = rest.rsplit_once('|')?;
    let id: [u8; 16] = decode_hex(hexid)?.try_into().ok()?;
    let key = if hexkey == "-" {
        match sort {
            SortOrder::YearAsc | SortOrder::YearDesc | SortOrder::DateReleasedDesc => {
                CursorKey::Null
            }
            _ => return None,
        }
    } else {
        let text = String::from_utf8(decode_hex(hexkey)?).ok()?;
        match sort {
            SortOrder::YearAsc | SortOrder::YearDesc => CursorKey::Int(text.parse().ok()?),
            SortOrder::IndexAsc => {
                let (outer, inner) = text.split_once('.')?;
                CursorKey::Pair(outer.parse().ok()?, inner.parse().ok()?)
            }
            _ => CursorKey::Text(text),
        }
    };
    Some(Keyset { key, id })
}

fn push_cursor_clause(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    sort: SortOrder,
    ks: Keyset,
) {
    let id = Value::Blob(ks.id.to_vec());
    // Placeholders are numbered off the live param count, so each arm
    // pushes its values in the same order the clause references them.
    match (sort, ks.key) {
        (SortOrder::IndexAsc, CursorKey::Pair(outer, inner)) => {
            clauses.push(format!(
                "(ifnull(parent_index, 0), ifnull(index_number, 0), id) > (?{}, ?{}, ?{})",
                params.len() + 1,
                params.len() + 2,
                params.len() + 3
            ));
            params.extend([Value::Integer(outer), Value::Integer(inner), id]);
        }
        (SortOrder::DateAddedDesc, CursorKey::Text(key)) => {
            clauses.push(format!(
                "(added_at, id) < (?{}, ?{})",
                params.len() + 1,
                params.len() + 2
            ));
            params.extend([Value::Text(key), id]);
        }
        (SortOrder::DateAddedAsc, CursorKey::Text(key)) => {
            clauses.push(format!(
                "(added_at, id) > (?{}, ?{})",
                params.len() + 1,
                params.len() + 2
            ));
            params.extend([Value::Text(key), id]);
        }
        (SortOrder::TitleAsc, CursorKey::Text(key)) => {
            clauses.push(format!(
                "(title_key, id) > (?{}, ?{})",
                params.len() + 1,
                params.len() + 2
            ));
            params.extend([Value::Text(key), id]);
        }
        (SortOrder::TitleDesc, CursorKey::Text(key)) => {
            clauses.push(format!(
                "(title_key, id) < (?{}, ?{})",
                params.len() + 1,
                params.len() + 2
            ));
            params.extend([Value::Text(key), id]);
        }
        (SortOrder::YearAsc, CursorKey::Int(year)) => {
            clauses.push(format!(
                "(year, id) > (?{}, ?{})",
                params.len() + 1,
                params.len() + 2
            ));
            params.extend([Value::Integer(year), id]);
        }
        (SortOrder::YearAsc, CursorKey::Null) => {
            // ASC puts NULL years first; a NULL key therefore still
            // admits every non-NULL row after the remaining NULLs.
            clauses.push(format!(
                "((year IS NULL AND id > ?{}) OR year IS NOT NULL)",
                params.len() + 1
            ));
            params.push(id);
        }
        (SortOrder::YearDesc, CursorKey::Int(year)) => {
            // DESC puts NULL years last, so they always stay eligible
            // while the key is non-NULL.
            clauses.push(format!(
                "((year, id) < (?{}, ?{}) OR year IS NULL)",
                params.len() + 1,
                params.len() + 2
            ));
            params.extend([Value::Integer(year), id]);
        }
        (SortOrder::YearDesc, CursorKey::Null) => {
            clauses.push(format!("year IS NULL AND id < ?{}", params.len() + 1));
            params.push(id);
        }
        (SortOrder::DateReleasedDesc, CursorKey::Text(date)) => {
            clauses.push(format!(
                "((release_date, id) < (?{}, ?{}) OR release_date IS NULL)",
                params.len() + 1,
                params.len() + 2
            ));
            params.extend([Value::Text(date), id]);
        }
        (SortOrder::AuthorAsc, CursorKey::Text(key)) => {
            clauses.push(format!(
                "(author_key, id) > (?{}, ?{})",
                params.len() + 1,
                params.len() + 2
            ));
            params.extend([Value::Text(key), id]);
        }
        (SortOrder::SeriesAsc, CursorKey::Text(key)) => {
            clauses.push(format!(
                "(series_key, id) > (?{}, ?{})",
                params.len() + 1,
                params.len() + 2
            ));
            params.extend([Value::Text(key), id]);
        }
        (SortOrder::DateReleasedDesc, CursorKey::Null) => {
            clauses.push(format!(
                "release_date IS NULL AND id < ?{}",
                params.len() + 1
            ));
            params.push(id);
        }
        // parse_cursor keeps sort and key shape in agreement; a
        // mismatch here means no clause, same as no cursor.
        _ => {}
    }
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    // Only even-length ASCII can be sliced pairwise below; anything
    // else is just "no cursor".
    if !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}
