// SPDX-License-Identifier: AGPL-3.0-only

//! A shelf of books beside a large film library: a page by author or
//! series, and a page of authors, read down their indexes and stop, where a
//! plan sorting the whole set takes seconds. Rows go in by SQL, as the
//! store's own writes would take longer than the reads under test.

use std::time::{Duration, Instant};

use noflex_core::LibraryId;
use noflex_storage::{
    BookGrouping, BookGroupsQuery, ListWorksQuery, SortOrder, Storage,
    domain::{Library, LibraryKind},
};
use turso::Value;

use crate::{TursoStore, convert::uuid_to_blob, repo::book_shelf::tag_sort_key};

const BOOKS: usize = 1200;
const AUTHORS: usize = 120;
/// Films with an actor each, whose people share `person` with the authors.
const FILMS: usize = 4000;

/// Far above what reading one page down an index takes on a loaded machine
/// (a quarter second for authors, unoptimized), far below a plan that reads
/// the library for every author (seven seconds).
const BOUND: Duration = Duration::from_millis(1500);

fn blob(uuid: uuid::Uuid) -> Value {
    Value::Blob(uuid_to_blob(uuid))
}

async fn timed<T>(what: &str, read: impl std::future::Future<Output = T>) -> T {
    let started = Instant::now();
    let out = read.await;
    let took = started.elapsed();
    assert!(took < BOUND, "{what} took {took:?}");
    out
}

async fn library(store: &TursoStore, name: &str, kind: LibraryKind) -> LibraryId {
    let library = Library {
        id: LibraryId::new(),
        name: name.into(),
        kind,
        paths: Vec::new(),
        ..Default::default()
    };
    store.upsert_library(&library).await.unwrap();
    library.id
}

async fn work(conn: &turso::Connection, library: LibraryId, kind: &str, n: usize) -> uuid::Uuid {
    let id = uuid::Uuid::now_v7();
    conn.execute(
        "INSERT INTO works (id, kind, library_id, title, sort_title, added_at, updated_at, root_id) \
         VALUES (?1, ?2, ?3, ?4, ?4, '2020-01-01T00:00:00Z', '2020-01-01T00:00:00Z', ?1)",
        vec![
            blob(id),
            Value::Text(kind.into()),
            blob(library.into_uuid()),
            Value::Text(format!("{kind} {n:05}")),
        ],
    )
    .await
    .unwrap();
    id
}

async fn person(conn: &turso::Connection, name: &str) -> uuid::Uuid {
    let id = uuid::Uuid::now_v7();
    conn.execute(
        "INSERT INTO tags (id, namespace, slug, display, sort_key) VALUES (?1, 'person', ?2, ?2, ?3)",
        vec![
            blob(id),
            Value::Text(name.into()),
            Value::Text(tag_sort_key("person", name)),
        ],
    )
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn a_shelf_page_reads_down_its_index() {
    let store = TursoStore::open_temp().await.unwrap();
    store.migrate().await.unwrap();
    let books = library(&store, "books", LibraryKind::Books).await;
    let films = library(&store, "films", LibraryKind::Movies).await;
    {
        let conn = store.writers.acquire().await.unwrap();
        conn.execute("BEGIN", ()).await.unwrap();
        let mut authors = Vec::new();
        for n in 0..AUTHORS {
            authors.push(person(&conn, &format!("Given{n} Author{n:04}")).await);
        }
        for n in 0..BOOKS {
            let book = work(&conn, books, "book", n).await;
            let author = authors[n % AUTHORS];
            let key = tag_sort_key("person", &format!("Given{0} Author{0:04}", n % AUTHORS));
            conn.execute(
                "UPDATE works SET author_key = ?2, series_key = ?3 WHERE id = ?1",
                vec![
                    blob(book),
                    Value::Text(format!("0{key}\u{1f}1\u{1f}book {n:05}")),
                    Value::Text(format!("1\u{1f}book {n:05}")),
                ],
            )
            .await
            .unwrap();
            conn.execute(
                "INSERT INTO book_shelf_groups (tag_id, work_id, work_key) VALUES (?1, ?2, ?3)",
                vec![blob(author), blob(book), Value::Text(format!("{n:05}"))],
            )
            .await
            .unwrap();
        }
        for n in 0..FILMS {
            let film = work(&conn, films, "movie", n).await;
            // Actors sort among the authors, so a page of authors passes them.
            let actor = person(&conn, &format!("Actor{n} Author{:04}x", n % AUTHORS)).await;
            conn.execute(
                "INSERT INTO tag_assignments (tag_id, target_kind, target_id, source) \
                 VALUES (?1, 'work', ?2, 'provider:test')",
                vec![blob(actor), blob(film)],
            )
            .await
            .unwrap();
        }
        conn.execute("COMMIT", ()).await.unwrap();
    }

    for sort in [SortOrder::AuthorAsc, SortOrder::SeriesAsc] {
        let page = timed(
            &format!("{sort:?}"),
            store.list_works(&ListWorksQuery {
                library: Some(books),
                recursive: true,
                sort,
                limit: 60,
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        assert_eq!(page.items.len(), 60);
        assert!(page.has_next);
    }
    let first = timed(
        "authors",
        store.list_book_groups(&BookGroupsQuery {
            library: Some(books),
            by: BookGrouping::Author,
            samples: 5,
            limit: 60,
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    assert_eq!(first.items.len(), 60);
    assert_eq!(first.items[0].sort_name, "Author0000, Given0");
    assert!(first.items.iter().all(|g| g.work_count == 10));
    let next = timed(
        "the next page of authors",
        store.list_book_groups(&BookGroupsQuery {
            library: Some(books),
            by: BookGrouping::Author,
            samples: 5,
            limit: 60,
            cursor: first.end_cursor,
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    assert_eq!(next.items[0].sort_name, "Author0060, Given60");
}
