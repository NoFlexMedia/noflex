// SPDX-License-Identifier: AGPL-3.0-only
//
// The shelf of books: each book's place when ordered by author or by series
// (`works.author_key`, `works.series_key`) and the authors and series it's
// gathered under (`book_shelf_groups`), derived here from its tags whenever
// the book, its `person` or `series` tags, or such a tag's name changes, so a
// shelf of tens of thousands reads a page down an index rather than sorting.

use noflex_core::{
    TagId,
    text::{person_sort_name, sort_fold, title_sort_key},
};
use noflex_storage::{
    domain::{BookGroup, Work},
    error::StorageResult,
    query::{BookGrouping, BookGroupsQuery, ItemPage, PageCursor},
};
use turso::{Connection, Value};

use crate::{
    convert::{col_blob, col_int, col_text, col_text_opt, parse_json, uuid_to_blob},
    error::map_turso,
    repo::{
        list_works::{push_access_filter, push_category_filter},
        tags::row_to_tag,
        works::row_to_work,
    },
};

/// Between the parts of a key: below every character a name holds, so a
/// shorter name sorts before a longer one it begins.
const SEP: char = '\u{1f}';

/// The kinds a shelf holds, as `works.kind` spells them.
const BOOK_KINDS: &str = "('book', 'audio_book')";

/// What `display` is ordered by within `namespace`: a person by surname, a
/// title or anything else without its leading article.
pub(crate) fn tag_sort_key(namespace: &str, display: &str) -> String {
    if namespace == "person" {
        sort_fold(&person_sort_name(display))
    } else {
        title_sort_key(display)
    }
}

/// A position as written ("3", "2.5", "Book 4") as text that sorts in its
/// number's order; after every number when it has none.
fn position_key(position: Option<&str>) -> String {
    let number = position.and_then(|position| {
        let start = position.find(|c: char| c.is_ascii_digit())?;
        let digits: String = position[start..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        digits.trim_end_matches('.').parse::<f64>().ok()
    });
    match number {
        // Wide enough for any real series; anything past it shares the top.
        Some(n) if n.is_finite() => format!("{:017.6}", n.clamp(0.0, 1e9)),
        _ => "~".to_string(),
    }
}

/// One of a book's `person` or `series` tags, as a shelf reads it.
struct Credit {
    tag: Vec<u8>,
    sort_key: String,
    /// Billing order for an author, else the position as written.
    order: i64,
    position: Option<String>,
}

const BOOK: &str = "SELECT kind, title, author_key FROM works WHERE id = ?1";

const CREDITS: &str = "SELECT t.id, t.namespace, t.sort_key, a.metadata \
    FROM tag_assignments a JOIN tags t ON t.id = a.tag_id \
    WHERE a.target_kind = 'work' AND a.target_id = ?1 AND t.namespace IN ('person', 'series')";

/// Derive the shelf keys and groups of the work `work` (a `works.id` blob)
/// from its tags. Anything but a book is left without; a book that stopped
/// being one loses them.
pub(crate) async fn refresh(conn: &Connection, work: &[u8]) -> StorageResult<()> {
    let id = Value::Blob(work.to_vec());
    let mut rows = conn
        .query(BOOK, vec![id.clone()])
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(());
    };
    let kind = col_text(&row.get_value(0).map_err(map_turso)?)?.to_string();
    let title = col_text(&row.get_value(1).map_err(map_turso)?)?.to_string();
    let keyed = col_text_opt(&row.get_value(2).map_err(map_turso)?)?.is_some();
    drop(rows);
    if !matches!(kind.as_str(), "book" | "audio_book") {
        if keyed {
            conn.execute(
                "UPDATE works SET author_key = NULL, series_key = NULL WHERE id = ?1",
                vec![id.clone()],
            )
            .await
            .map_err(map_turso)?;
            conn.execute("DELETE FROM book_shelf_groups WHERE work_id = ?1", vec![id])
                .await
                .map_err(map_turso)?;
        }
        return Ok(());
    }

    let mut authors: Vec<Credit> = Vec::new();
    let mut series: Vec<Credit> = Vec::new();
    let mut rows = conn
        .query(CREDITS, vec![id.clone()])
        .await
        .map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let tag = col_blob(&row.get_value(0).map_err(map_turso)?)?.to_vec();
        let namespace = col_text(&row.get_value(1).map_err(map_turso)?)?.to_string();
        let sort_key = col_text(&row.get_value(2).map_err(map_turso)?)?.to_string();
        let metadata: serde_json::Value =
            parse_json(col_text(&row.get_value(3).map_err(map_turso)?)?)?;
        if namespace == "series" {
            let position = match &metadata["position"] {
                serde_json::Value::String(position) => Some(position.clone()),
                serde_json::Value::Number(position) => Some(position.to_string()),
                _ => None,
            };
            series.push(Credit {
                tag,
                sort_key,
                order: 0,
                position,
            });
        } else if metadata["credits"].as_array().is_some_and(|credits| {
            credits.iter().any(|credit| {
                credit["role"]
                    .as_str()
                    .is_some_and(|role| role.eq_ignore_ascii_case("author"))
            })
        }) {
            authors.push(Credit {
                tag,
                sort_key,
                order: metadata["order"].as_i64().unwrap_or(i64::MAX),
                position: None,
            });
        }
    }
    drop(rows);
    authors.sort_by(|a, b| (a.order, &a.sort_key).cmp(&(b.order, &b.sort_key)));
    // A book in several series (a sub-series and its universe) shelves under
    // the one that numbers it, then the first by name.
    series.sort_by(|a, b| {
        (a.position.is_none(), &a.sort_key).cmp(&(b.position.is_none(), &b.sort_key))
    });

    let title = title_sort_key(&title);
    let in_series = match series.first() {
        Some(first) => format!(
            "0{}{SEP}{}",
            first.sort_key,
            position_key(first.position.as_deref())
        ),
        None => "1".to_string(),
    };
    let author_key = match authors.first() {
        Some(first) => format!("0{}{SEP}{in_series}{SEP}{title}", first.sort_key),
        None => format!("1{SEP}{in_series}{SEP}{title}"),
    };
    let series_key = format!("{in_series}{SEP}{title}");
    conn.execute(
        "UPDATE works SET author_key = ?2, series_key = ?3 WHERE id = ?1",
        vec![id.clone(), Value::Text(author_key), Value::Text(series_key)],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        "DELETE FROM book_shelf_groups WHERE work_id = ?1",
        vec![id.clone()],
    )
    .await
    .map_err(map_turso)?;
    let groups = authors
        .iter()
        .map(|author| (author, format!("{in_series}{SEP}{title}")))
        .chain(series.iter().map(|series| {
            (
                series,
                format!("{}{SEP}{title}", position_key(series.position.as_deref())),
            )
        }));
    for (credit, key) in groups {
        conn.execute(
            "INSERT INTO book_shelf_groups (tag_id, work_id, work_key) VALUES (?1, ?2, ?3) \
             ON CONFLICT (tag_id, work_id) DO NOTHING",
            vec![
                Value::Blob(credit.tag.clone()),
                id.clone(),
                Value::Text(key),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

/// [`refresh`] every book shelved under `tag`, as its name orders them.
pub(crate) async fn refresh_tag(conn: &Connection, tag: TagId) -> StorageResult<()> {
    let mut rows = conn
        .query(
            "SELECT work_id FROM book_shelf_groups WHERE tag_id = ?1",
            vec![Value::Blob(uuid_to_blob(tag.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let mut works = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        works.push(col_blob(&row.get_value(0).map_err(map_turso)?)?.to_vec());
    }
    drop(rows);
    for work in works {
        refresh(conn, &work).await?;
    }
    Ok(())
}

/// The scope `q` names, as clauses on a `works` row, with their parameters
/// numbered from `params`' length. Each is checked on a book found through
/// `book_shelf_groups` (joined `CROSS JOIN`, which keeps that order), never
/// used to find books.
fn scope(q: &BookGroupsQuery, params: &mut Vec<Value>) -> Vec<String> {
    let mut clauses = vec![format!("works.kind IN {BOOK_KINDS}")];
    if let Some(user) = q.access_user_id {
        push_access_filter(&mut clauses, params, user);
    }
    match q.library {
        Some(library) => {
            // Unary plus: as an index, `library_id` would lead the plan to
            // read the whole library for every group.
            clauses.push(format!("+works.library_id = ?{}", params.len() + 1));
            params.push(Value::Blob(uuid_to_blob(library.into_uuid())));
        }
        None => clauses.push(crate::repo::restrictions::outside_photo_libraries("works")),
    }
    if let Some(category) = q.category {
        push_category_filter(&mut clauses, params, category);
    }
    clauses
}

/// A group's place in a listing, as its cursor carries it.
fn mint_cursor(sort_key: &str, tag: &[u8]) -> PageCursor {
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    PageCursor(format!("g:{}|{}", hex(sort_key.as_bytes()), hex(tag)))
}

fn parse_cursor(cursor: &PageCursor) -> Option<(String, Vec<u8>)> {
    let (key, tag) = cursor.0.strip_prefix("g:")?.split_once('|')?;
    let decode = |hex: &str| -> Option<Vec<u8>> {
        if !hex.len().is_multiple_of(2) || !hex.is_ascii() {
            return None;
        }
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
            .collect()
    };
    let tag = decode(tag)?;
    (tag.len() == 16).then_some(())?;
    Some((String::from_utf8(decode(key)?).ok()?, tag))
}

const TAG_COLUMNS: &str =
    "grp.id, grp.namespace, grp.slug, grp.display, grp.parent_id, grp.metadata, grp.sort_key";

const WORK_COLUMNS: &str = "works.id, works.kind, works.parent_id, works.library_id, \
    works.title, works.sort_title, works.year, works.release_date, works.overview, \
    works.external_ids_json, works.index_number, works.index_end, works.parent_index, \
    works.metadata_status, works.added_at, works.updated_at, works.tagline, \
    works.original_title, works.community_rating, works.locked_fields_json, \
    works.metadata_provider, works.scan_key";

/// [`Storage::list_book_groups`](noflex_storage::Storage::list_book_groups).
///
/// Reads `tags` down `tags_sorted` within the grouping's namespace and keeps
/// each tag with a book in scope, one probe of `book_shelf_groups` apiece, so
/// the actors among `person` cost little and the read stops with the page.
pub(crate) async fn groups(
    conn: &Connection,
    q: &BookGroupsQuery,
) -> StorageResult<ItemPage<BookGroup>> {
    let namespace = match q.by {
        BookGrouping::Author => "person",
        BookGrouping::Series => "series",
    };
    let mut params = vec![Value::Text(namespace.to_string())];
    let mut clauses = vec!["grp.namespace = ?1".to_string()];
    if let Some((key, tag)) = q.cursor.as_ref().and_then(parse_cursor) {
        clauses.push(format!(
            "(grp.sort_key, grp.id) > (?{}, ?{})",
            params.len() + 1,
            params.len() + 2
        ));
        params.extend([Value::Text(key), Value::Blob(tag)]);
    }
    let in_scope = scope(q, &mut params);
    clauses.push(format!(
        "EXISTS (SELECT 1 FROM book_shelf_groups g CROSS JOIN works ON works.id = g.work_id \
         WHERE g.tag_id = grp.id AND {})",
        in_scope.join(" AND ")
    ));
    let limit = i64::from(q.limit.max(1));
    let sql = format!(
        "SELECT {TAG_COLUMNS} FROM tags grp INDEXED BY tags_sorted WHERE {} \
         ORDER BY grp.sort_key, grp.id LIMIT {}",
        clauses.join(" AND "),
        limit + 1
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let tag = row_to_tag(&row)?;
        let sort_key = col_text(&row.get_value(6).map_err(map_turso)?)?.to_string();
        found.push((tag, sort_key));
    }
    drop(rows);
    let has_next = found.len() as i64 > limit;
    found.truncate(limit as usize);

    let mut items = Vec::with_capacity(found.len());
    let mut item_cursors = Vec::with_capacity(found.len());
    for (tag, sort_key) in found {
        let mut params = vec![Value::Blob(uuid_to_blob(tag.id.into_uuid()))];
        let in_scope = scope(q, &mut params).join(" AND ");
        let from = format!(
            "FROM book_shelf_groups g CROSS JOIN works ON works.id = g.work_id \
             WHERE g.tag_id = ?1 AND {in_scope}"
        );
        let mut rows = conn
            .query(&format!("SELECT COUNT(*) {from}"), params.clone())
            .await
            .map_err(map_turso)?;
        let work_count = match rows.next().await.map_err(map_turso)? {
            Some(row) => col_int(&row.get_value(0).map_err(map_turso)?)?,
            None => 0,
        };
        drop(rows);
        let mut works: Vec<Work> = Vec::new();
        if q.samples > 0 {
            let mut rows = conn
                .query(
                    &format!(
                        "SELECT {WORK_COLUMNS} {from} ORDER BY g.work_key, works.id LIMIT {}",
                        q.samples
                    ),
                    params,
                )
                .await
                .map_err(map_turso)?;
            while let Some(row) = rows.next().await.map_err(map_turso)? {
                works.push(row_to_work(&row)?);
            }
        }
        item_cursors.push(mint_cursor(&sort_key, &uuid_to_blob(tag.id.into_uuid())));
        let sort_name = match q.by {
            BookGrouping::Author => person_sort_name(&tag.display),
            BookGrouping::Series => tag.display.clone(),
        };
        items.push(BookGroup {
            sort_name,
            work_count: u32::try_from(work_count).unwrap_or(u32::MAX),
            works,
            tag,
        });
    }
    Ok(ItemPage {
        end_cursor: item_cursors.last().cloned(),
        items,
        item_cursors,
        has_next,
    })
}

/// The works whose `source` assignments go with it that a shelf holds, for
/// [`refresh`]ing once they've gone.
pub(crate) async fn books_tagged_by(
    conn: &Connection,
    source: &str,
) -> StorageResult<Vec<Vec<u8>>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT DISTINCT a.target_id FROM tag_assignments a \
                 JOIN works w ON w.id = a.target_id \
                 WHERE a.source = ?1 AND a.target_kind = 'work' AND w.kind IN {BOOK_KINDS}"
            ),
            vec![Value::Text(source.to_string())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(col_blob(&row.get_value(0).map_err(map_turso)?)?.to_vec());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_sort_as_numbers_and_unnumbered_last() {
        let keys: Vec<String> = [Some("10"), Some("2.5"), Some("Book 3"), None, Some("2")]
            .into_iter()
            .map(position_key)
            .collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(
            sorted,
            [
                keys[4].clone(),
                keys[1].clone(),
                keys[2].clone(),
                keys[0].clone(),
                keys[3].clone()
            ]
        );
    }

    #[test]
    fn cursors_round_trip_and_refuse_junk() {
        let tag = [7u8; 16];
        let cursor = mint_cursor("le guin, ursula k.", &tag);
        assert_eq!(
            parse_cursor(&cursor),
            Some(("le guin, ursula k.".to_string(), tag.to_vec()))
        );
        assert_eq!(parse_cursor(&PageCursor("g:zz|00".into())), None);
        assert_eq!(parse_cursor(&PageCursor("t:00|00".into())), None);
    }

    #[test]
    fn people_sort_by_surname_and_series_without_articles() {
        assert_eq!(
            tag_sort_key("person", "Ursula K. Le Guin"),
            "le guin, ursula k."
        );
        assert_eq!(tag_sort_key("series", "The Expanse"), "expanse");
    }
}
