// SPDX-License-Identifier: AGPL-3.0-only
//
// Copying a closed database into a new file, sealed under another key or
// none, for the server to swap in when it changes whether its database is
// encrypted at rest.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use noflex_storage::error::StorageResult;
use turso::{Builder, Connection, Value};

use crate::{
    connection::CIPHER,
    error::{backend_msg, map_turso},
};

/// What Turso keeps beside a database file: its WAL, shared memory and
/// MVCC log. Each is named from the database's, so a file that takes the
/// database's place must not find its predecessor's beside it.
pub fn side_files(db: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = ["-wal", "-shm"]
        .iter()
        .map(|suffix| {
            let mut name = db.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        })
        .collect();
    // The MVCC log replaces the extension rather than adding to it.
    out.push(db.with_extension("db-log"));
    out
}

/// Copy the database at `source`, opened with `source_key`, to a new file at
/// `dest`, encrypted with `dest_key` or plain without one, indexes and
/// full-text indexes rebuilt from the rows. `source` must be closed: nothing
/// else may hold it while it's read.
///
/// `source` is checkpointed, so once this returns everything it holds is in
/// its main file and the files [`side_files`] names are empty or missing.
/// `dest` is complete in its main file and checked table by table against
/// `source`; it isn't synced, and its own side files may be left beside it.
///
/// # Errors
/// When `source` won't open with `source_key`, `dest` exists and isn't
/// empty, the copy fails, `source` keeps anything beside its main file, or
/// a table of the copy doesn't hold as many rows as the source's. A failure leaves `source` as it was and may leave a
/// partial `dest` behind, which the caller removes.
pub async fn copy_database(
    source: &Path,
    source_key: Option<&[u8; 32]>,
    dest: &Path,
    dest_key: Option<&[u8; 32]>,
) -> StorageResult<()> {
    let expected = {
        // `VACUUM INTO` encrypts a copy only when the connection it runs on
        // opted into encryption, plain source or not.
        let db = open(source, source_key, true).await?;
        let conn = db.connect().map_err(map_turso)?;
        drain(&conn, "PRAGMA wal_checkpoint(TRUNCATE)").await?;
        let target = match dest_key {
            Some(key) => format!(
                "file:{}?cipher={CIPHER}&hexkey={}",
                uri_path(dest)?,
                hex::encode(key)
            ),
            None => utf8(dest)?.to_owned(),
        };
        conn.execute("VACUUM INTO ?1", vec![Value::Text(target)])
            .await
            .map_err(map_turso)?;
        let counts = row_counts(&conn).await?;
        drain(&conn, "PRAGMA wal_checkpoint(TRUNCATE)").await?;
        counts
    };
    for side in side_files(source) {
        match std::fs::metadata(&side) {
            Ok(meta) if meta.len() > 0 => {
                return Err(backend_msg(format!(
                    "{} still holds {} bytes after a checkpoint",
                    side.display(),
                    meta.len()
                )));
            }
            _ => {}
        }
    }
    let db = open(dest, dest_key, false).await?;
    let conn = db.connect().map_err(map_turso)?;
    let copied = row_counts(&conn).await?;
    if copied != expected {
        let differ: Vec<&str> = expected
            .iter()
            .filter(|(table, rows)| copied.get(*table) != Some(rows))
            .map(|(table, _)| table.as_str())
            .chain(
                copied
                    .keys()
                    .filter(|table| !expected.contains_key(*table))
                    .map(String::as_str),
            )
            .collect();
        return Err(backend_msg(format!(
            "the copy differs from the database in {}",
            differ.join(", ")
        )));
    }
    Ok(())
}

async fn open(
    path: &Path,
    key: Option<&[u8; 32]>,
    may_encrypt_copies: bool,
) -> StorageResult<turso::Database> {
    let mut builder = Builder::new_local(utf8(path)?)
        .experimental_index_method(true)
        .experimental_encryption(may_encrypt_copies || key.is_some());
    if let Some(key) = key {
        builder = builder.with_encryption(turso::EncryptionOpts {
            cipher: CIPHER.into(),
            hexkey: hex::encode(key),
        });
    }
    builder.build().await.map_err(map_turso)
}

async fn drain(conn: &Connection, sql: &str) -> StorageResult<()> {
    let mut rows = conn.query(sql, ()).await.map_err(map_turso)?;
    while rows.next().await.map_err(map_turso)?.is_some() {}
    Ok(())
}

/// Rows in each table that holds them, by name: tables NoFlex made, not the
/// engine's own, whose layout a rebuild may change.
async fn row_counts(conn: &Connection) -> StorageResult<BTreeMap<String, i64>> {
    let mut names = Vec::new();
    let mut rows = conn
        .query(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND rootpage != 0 \
             AND substr(name, 1, 7) != 'sqlite_' \
             AND substr(name, 1, 17) != '__turso_internal_'",
            (),
        )
        .await
        .map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        if let Value::Text(name) = row.get_value(0).map_err(map_turso)? {
            names.push(name);
        }
    }
    drop(rows);
    let mut counts = BTreeMap::new();
    for name in names {
        let sql = format!("SELECT count(*) FROM \"{}\"", name.replace('"', "\"\""));
        let mut rows = conn.query(&sql, ()).await.map_err(map_turso)?;
        let count = match rows.next().await.map_err(map_turso)? {
            Some(row) => match row.get_value(0).map_err(map_turso)? {
                Value::Integer(count) => count,
                other => return Err(backend_msg(format!("count of {name}: {other:?}"))),
            },
            None => 0,
        };
        counts.insert(name, count);
    }
    Ok(counts)
}

fn utf8(path: &Path) -> StorageResult<&str> {
    path.to_str()
        .ok_or_else(|| backend_msg("db path is not valid UTF-8"))
}

/// `path` as a `file:` URI's path: the characters a URI gives meaning to
/// escaped, so a folder named with `?`, `#` or `%` stays part of it.
fn uri_path(path: &Path) -> StorageResult<String> {
    let mut out = String::new();
    for c in utf8(path)?.chars() {
        match c {
            '%' => out.push_str("%25"),
            '?' => out.push_str("%3F"),
            '#' => out.push_str("%23"),
            c => out.push(c),
        }
    }
    Ok(out)
}
