// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::{HashMap, HashSet};

use noflex_core::{UserId, WorkId, WorkKind};
use noflex_storage::{
    domain::{ContentCategory, Work},
    error::StorageResult,
    query::{ARRIVED_APART, ListWorksQuery},
};
use time::OffsetDateTime;
use turso::{Connection, Value};

use crate::{
    convert::{dt_to_text, uuid_to_blob},
    error::map_turso,
    repo::{
        list_works::{self, push_access_filter, push_category_filter},
        works::row_to_work,
    },
};

/// The most later arrivals read: a guard for a library holding fewer
/// top-level works than the shelf asks for, where nothing bounds them by
/// time. Cutting the oldest only merges fewer episodes into their season.
const MAX_ARRIVALS: u32 = 4000;

/// [`Storage::recently_added`](noflex_storage::Storage::recently_added).
pub(crate) async fn list(
    conn: &Connection,
    user: UserId,
    category: Option<ContentCategory>,
    limit: u32,
) -> StorageResult<Vec<Work>> {
    let limit = limit.max(1);
    let top_level = list_works::list(
        conn,
        &ListWorksQuery {
            access_user_id: Some(user),
            category,
            limit,
            ..Default::default()
        },
    )
    .await?
    .items;
    // A full page of top-level works ends the shelf no earlier than its last
    // one, so only arrivals since then can place, and only episodes within
    // ARRIVED_APART before that can merge with them.
    let since = top_level
        .last()
        .filter(|_| top_level.len() == limit as usize)
        .map(|work| work.added_at - ARRIVED_APART);
    let arrivals = later_arrivals(conn, user, category, since).await?;

    let mut listed: Vec<(OffsetDateTime, Work)> = top_level
        .into_iter()
        .map(|work| (work.added_at, work))
        .collect();
    let mut merged = Vec::new();
    for mut group in by_season(arrivals) {
        let newest = group[0].added_at;
        let together = group
            .iter()
            .take_while(|work| newest - work.added_at <= ARRIVED_APART)
            .count();
        if group[0].kind == WorkKind::Season || together == 1 {
            listed.push((newest, group.swap_remove(0)));
        } else if let Some(season) = group[0].parent_id {
            merged.push((newest, season));
        }
    }
    let ids: Vec<WorkId> = merged.iter().map(|(_, season)| *season).collect();
    let mut seasons: HashMap<WorkId, Work> = visible(conn, user, &ids)
        .await?
        .into_iter()
        .map(|season| (season.id, season))
        .collect();
    listed.extend(
        merged
            .into_iter()
            .filter_map(|(at, id)| seasons.remove(&id).map(|season| (at, season))),
    );
    listed.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.id.into_uuid().cmp(&a.1.id.into_uuid()))
    });
    // Episodes filed straight under their series merge into the series,
    // which may be listed already.
    let mut seen = HashSet::new();
    Ok(listed
        .into_iter()
        .map(|(_, work)| work)
        .filter(|work| seen.insert(work.id))
        .take(limit as usize)
        .collect())
}

/// Each season's later arrivals, newest first, the groups in order of their
/// newest. A season's own arrival comes last in its group, as nothing in a
/// season arrives on its own until it has been there [`ARRIVED_APART`].
fn by_season(arrivals: Vec<Work>) -> Vec<Vec<Work>> {
    let mut order: Vec<WorkId> = Vec::new();
    let mut groups: HashMap<WorkId, Vec<Work>> = HashMap::new();
    for work in arrivals {
        let season = match work.kind {
            WorkKind::Season => Some(work.id),
            _ => work.parent_id,
        };
        let Some(season) = season else { continue };
        let group = groups.entry(season).or_default();
        if group.is_empty() {
            order.push(season);
        }
        group.push(work);
    }
    order
        .into_iter()
        .filter_map(|season| groups.remove(&season))
        .collect()
}

/// Seasons and episodes `user` can see that arrived apart from their parent,
/// newest first, since `since` if given.
async fn later_arrivals(
    conn: &Connection,
    user: UserId,
    category: Option<ContentCategory>,
    since: Option<OffsetDateTime>,
) -> StorageResult<Vec<Work>> {
    // Timestamps are canonical RFC 3339; the first 19 characters are what
    // `unixepoch` reads, to the second.
    let mut clauses = vec![
        "works.kind IN ('season', 'episode')".to_string(),
        format!(
            "unixepoch(substr(works.added_at, 1, 19)) - unixepoch(substr(parent.added_at, 1, 19)) >= {}",
            ARRIVED_APART.whole_seconds()
        ),
    ];
    let mut params = Vec::new();
    if let Some(since) = since {
        clauses.push(format!("works.added_at >= ?{}", params.len() + 1));
        params.push(Value::Text(dt_to_text(since)?));
    }
    push_access_filter(&mut clauses, &mut params, user);
    if let Some(category) = category {
        let mut of_category = Vec::new();
        push_category_filter(&mut of_category, &mut params, category);
        clauses.push(format!(
            "works.root_id IN (SELECT id FROM works WHERE {})",
            of_category.join(" AND ")
        ));
    }
    let sql = format!(
        "SELECT works.id, works.kind, works.parent_id, works.library_id, works.title, \
            works.sort_title, works.year, works.release_date, works.overview, \
            works.external_ids_json, works.index_number, works.index_end, works.parent_index, \
            works.metadata_status, works.added_at, works.updated_at, works.tagline, \
            works.original_title, works.community_rating, works.locked_fields_json, \
            works.metadata_provider, works.scan_key \
         FROM works JOIN works parent ON parent.id = works.parent_id \
         WHERE {} ORDER BY works.added_at DESC, works.id DESC LIMIT {MAX_ARRIVALS}",
        clauses.join(" AND ")
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_work(&row)?);
    }
    Ok(out)
}

/// The works of `ids` that `user` can see, in no order.
async fn visible(conn: &Connection, user: UserId, ids: &[WorkId]) -> StorageResult<Vec<Work>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut params: Vec<Value> = ids
        .iter()
        .map(|id| Value::Blob(uuid_to_blob(id.into_uuid())))
        .collect();
    let placeholders = (1..=ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut clauses = vec![format!("id IN ({placeholders})")];
    push_access_filter(&mut clauses, &mut params, user);
    let sql = format!(
        "SELECT id, kind, parent_id, library_id, title, sort_title, year, release_date, \
            overview, external_ids_json, index_number, index_end, parent_index, \
            metadata_status, added_at, updated_at, tagline, original_title, community_rating, \
            locked_fields_json, metadata_provider, scan_key \
         FROM works WHERE {}",
        clauses.join(" AND ")
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(row_to_work(&row)?);
    }
    Ok(out)
}
