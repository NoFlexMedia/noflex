// SPDX-License-Identifier: AGPL-3.0-only
//
// A database made with a key: nothing of it reads on disk, it opens again
// only with that key, and its backups are as sealed as it is.

use noflex_core::{EmbeddingTarget, LibraryId, MetadataStatus, UserId, UserRole, WorkId, WorkKind};
use noflex_storage::{
    Storage,
    domain::{Library, LibraryKind, User, Work},
    query::SearchFilters,
};
use noflex_storage_turso::{TursoOptions, TursoStore, copy_database, side_files};
use tempfile::TempDir;
use time::OffsetDateTime;

const KEY: [u8; 32] = [7; 32];

fn options(key: [u8; 32]) -> TursoOptions {
    TursoOptions {
        encryption_key: Some(key),
        ..TursoOptions::default()
    }
}

fn user(name: &str) -> User {
    User {
        id: UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: "argon2id$placeholder".into(),
        is_admin: false,
        role: UserRole::User,
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    }
}

/// Every file Turso keeps for `db`, read whole.
fn on_disk(dir: &std::path::Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(dir).expect("dir") {
        bytes.extend(std::fs::read(entry.expect("entry").path()).expect("read"));
    }
    bytes
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[tokio::test]
async fn an_encrypted_database_reads_only_with_its_key() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("noflex.db");
    let someone = user("marguerite-unmistakable");
    {
        let store = TursoStore::open_with_options(&path, options(KEY))
            .await
            .expect("create");
        store.migrate().await.expect("migrate");
        store.upsert_user(&someone).await.expect("user");
    }
    let bytes = on_disk(dir.path());
    assert!(!contains(&bytes, b"marguerite-unmistakable"));
    assert!(!contains(&bytes, b"CREATE TABLE"));
    assert!(!contains(&bytes, b"SQLite format 3"));

    assert!(
        TursoStore::open_with_options(&path, options([8; 32]))
            .await
            .is_err(),
        "a wrong key opens nothing"
    );

    let store = TursoStore::open_with_options(&path, options(KEY))
        .await
        .expect("reopen");
    store.migrate().await.expect("migrate again");
    let found = store.get_user(someone.id).await.expect("read");
    assert_eq!(
        found.map(|user| user.username),
        Some(someone.username.clone())
    );

    let mut backup = Vec::new();
    store.backup_to(&mut backup).await.expect("backup");
    assert!(!contains(&backup, b"marguerite-unmistakable"));
    let restored_dir = TempDir::new().expect("tempdir");
    let restored = restored_dir.path().join("noflex.db");
    std::fs::write(&restored, &backup).expect("restore");
    let store = TursoStore::open_with_options(&restored, options(KEY))
        .await
        .expect("open the backup with the key");
    let found = store.get_user(someone.id).await.expect("read backup");
    assert_eq!(found.map(|user| user.username), Some(someone.username));
}

fn work(library_id: LibraryId, title: &str) -> Work {
    let now = OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind: WorkKind::Movie,
        parent_id: None,
        library_id,
        title: title.into(),
        sort_title: title.to_lowercase(),
        year: None,
        release_date: None,
        overview: Some(format!("{title}, told at length")),
        external_ids: vec![],
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: vec![],
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    }
}

/// What the copies must keep: a user, works found by their full-text
/// indexes, and a work's vector.
struct Kept {
    someone: User,
    found: WorkId,
}

async fn fill(store: &TursoStore) -> Kept {
    store.migrate().await.expect("migrate");
    let someone = user("marguerite-unmistakable");
    store.upsert_user(&someone).await.expect("user");
    let library = Library {
        id: LibraryId::new(),
        name: "Films".into(),
        kind: LibraryKind::Movies,
        paths: vec!["/srv/films".into()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let found = work(library.id, "Quixotically Unfindable");
    store.upsert_work(&found).await.expect("work");
    for n in 0..50 {
        store
            .upsert_work(&work(library.id, &format!("Filler {n}")))
            .await
            .expect("filler");
    }
    store
        .upsert_embedding(
            EmbeddingTarget::Work(found.id),
            "work_text",
            "m",
            &[1.0, 0.0, 0.0],
        )
        .await
        .expect("embed");
    Kept {
        someone,
        found: found.id,
    }
}

async fn holds(store: &TursoStore, kept: &Kept) {
    store.migrate().await.expect("migrate the copy");
    let user = store.get_user(kept.someone.id).await.expect("read user");
    assert_eq!(
        user.map(|user| user.username),
        Some(kept.someone.username.clone())
    );
    let hits = store
        .search_lexical("quixotically", &SearchFilters::default(), None, 10)
        .await
        .expect("search titles");
    assert_eq!(
        hits.iter().map(|hit| hit.work).collect::<Vec<_>>(),
        [kept.found],
        "the full-text index answers from the copy"
    );
    let hits = store
        .search_vector(
            "work_text",
            &[1.0, 0.0, 0.0],
            &SearchFilters::default(),
            None,
            5,
        )
        .await
        .expect("search vectors");
    assert_eq!(hits.first().map(|hit| hit.work), Some(kept.found));
}

/// Every table and index `path` declares, the engine's own included, and
/// how its full-text indexes score a title and a synopsis: a lookup that
/// misses the index scans and scores 0.
async fn schema(path: &std::path::Path, key: Option<[u8; 32]>) -> (Vec<String>, Vec<f64>) {
    let mut builder = turso::Builder::new_local(path.to_str().expect("utf-8"))
        .experimental_index_method(true)
        .experimental_encryption(key.is_some());
    if let Some(key) = key {
        builder = builder.with_encryption(turso::EncryptionOpts {
            cipher: "aegis256".into(),
            hexkey: key.iter().map(|b| format!("{b:02x}")).collect(),
        });
    }
    let db = builder.build().await.expect("open");
    let conn = db.connect().expect("connect");
    let mut out = (Vec::new(), Vec::new());
    for (sql, numbers) in [
        (
            "SELECT type || ' ' || name FROM sqlite_schema \
             WHERE type IN ('table', 'index') ORDER BY name",
            false,
        ),
        (
            "SELECT fts_score(title, sort_title, 'quixotically') FROM works \
             WHERE fts_match(title, sort_title, 'quixotically')",
            true,
        ),
        (
            "SELECT fts_score(overview, 'quixotically') FROM works \
             WHERE fts_match(overview, 'quixotically')",
            true,
        ),
    ] {
        let mut rows = conn.query(sql, ()).await.expect(sql);
        while let Some(row) = rows.next().await.expect("row") {
            match row.get_value(0).expect("value") {
                turso::Value::Text(name) if !numbers => out.0.push(name),
                turso::Value::Real(score) if numbers => out.1.push(score),
                other => panic!("{sql}: {other:?}"),
            }
        }
    }
    out
}

/// Whether everything `db` holds is in its main file, as a copy leaves its
/// source.
fn checkpointed(db: &std::path::Path) {
    for side in side_files(db) {
        let len = std::fs::metadata(&side).map_or(0, |m| m.len());
        assert_eq!(len, 0, "{} still holds {len} bytes", side.display());
    }
}

fn starts_with(path: &std::path::Path, magic: &[u8]) -> bool {
    std::fs::read(path).expect("read").starts_with(magic)
}

#[tokio::test]
async fn a_copy_changes_how_the_database_is_sealed_and_nothing_else() {
    let dir = TempDir::new().expect("tempdir");
    let plain = dir.path().join("plain.db");
    let kept = {
        let store = TursoStore::open(&plain).await.expect("create plain");
        fill(&store).await
    };
    assert!(starts_with(&plain, b"SQLite format 3\0"));

    let declared = schema(&plain, None).await;
    assert!(
        declared
            .0
            .iter()
            .any(|name| name == "index works_title_fts"),
        "{declared:?}"
    );
    assert!(
        declared.1.len() == 2 && declared.1.iter().all(|score| *score > 0.0),
        "both full-text indexes find the work: {declared:?}"
    );

    let sealed = dir.path().join("sealed.db");
    copy_database(&plain, None, &sealed, Some(&KEY))
        .await
        .expect("encrypt");
    assert_eq!(
        schema(&sealed, Some(KEY)).await,
        declared,
        "every index, full-text ones included, is made again and answers"
    );
    checkpointed(&plain);
    let bytes = std::fs::read(&sealed).expect("read sealed");
    assert!(bytes.starts_with(b"Turso\0"));
    assert!(!contains(&bytes, b"marguerite-unmistakable"));
    assert!(!contains(&bytes, b"Quixotically"));
    assert!(
        TursoStore::open_with_options(&sealed, options([8; 32]))
            .await
            .is_err(),
        "the copy opens only with its key"
    );
    {
        let store = TursoStore::open_with_options(&sealed, options(KEY))
            .await
            .expect("open sealed");
        holds(&store, &kept).await;
    }

    let unsealed = dir.path().join("unsealed.db");
    copy_database(&sealed, Some(&KEY), &unsealed, None)
        .await
        .expect("decrypt");
    checkpointed(&sealed);
    assert!(starts_with(&unsealed, b"SQLite format 3\0"));
    assert_eq!(schema(&unsealed, None).await, declared);
    let store = TursoStore::open(&unsealed).await.expect("open unsealed");
    holds(&store, &kept).await;
}

#[tokio::test]
async fn a_copy_needs_the_right_key_and_an_empty_destination() {
    let dir = TempDir::new().expect("tempdir");
    let sealed = dir.path().join("sealed.db");
    let kept = {
        let store = TursoStore::open_with_options(&sealed, options(KEY))
            .await
            .expect("create");
        fill(&store).await
    };
    let dest = dir.path().join("copy.db");
    assert!(
        copy_database(&sealed, Some(&[8; 32]), &dest, None)
            .await
            .is_err(),
        "a wrong key copies nothing"
    );
    std::fs::write(&dest, b"something already here").expect("occupy");
    assert!(
        copy_database(&sealed, Some(&KEY), &dest, None)
            .await
            .is_err(),
        "never over a file"
    );
    let store = TursoStore::open_with_options(&sealed, options(KEY))
        .await
        .expect("the source still opens");
    holds(&store, &kept).await;
}
