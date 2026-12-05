// SPDX-License-Identifier: AGPL-3.0-only

//! The key the database is encrypted with, `database.key` beside it.
//!
//! A database is made encrypted, with a fresh key, and opens only with that
//! key from then on. One made before the server encrypted its database
//! opens as it is.

use std::{
    io::{ErrorKind, Read as _},
    path::{Path, PathBuf},
};

use noflex_crypto::{CryptoError, SecretKey};

/// The key file, beside `noflex.db` in the data folder.
pub const KEY_FILE: &str = "database.key";

/// How an encrypted Turso database's first page starts; an unencrypted one
/// starts as SQLite's does.
const ENCRYPTED_MAGIC: &[u8] = b"Turso\0";
const PLAIN_MAGIC: &[u8] = b"SQLite format 3\0";

#[derive(Debug, thiserror::Error)]
pub enum DatabaseKeyError {
    #[error(
        "{path} is missing, but {db} was encrypted with it; restore it from a backup (the \
         database can't be read without it)"
    )]
    Missing { path: PathBuf, db: PathBuf },
    #[error("{db} is neither a database NoFlex made nor empty")]
    Unrecognized { db: PathBuf },
    #[error("read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Crypto(#[from] CryptoError),
}

/// The key to open `db` with, from `data_dir`: made with the key file when
/// the database is new, the key file's when the database was made
/// encrypted, and none for one made unencrypted.
///
/// # Errors
/// [`DatabaseKeyError::Missing`] when the database is encrypted and the key
/// file is gone: making a new key would leave the database unreadable.
pub fn database_key(data_dir: &Path, db: &Path) -> Result<Option<SecretKey>, DatabaseKeyError> {
    let path = data_dir.join(KEY_FILE);
    let mut head = [0u8; 16];
    let read = match std::fs::File::open(db) {
        Ok(mut file) => {
            let mut filled = 0;
            loop {
                match file.read(&mut head[filled..]) {
                    Ok(0) => break filled,
                    Ok(n) => filled += n,
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(source) => {
                        return Err(DatabaseKeyError::Read {
                            path: db.to_owned(),
                            source,
                        });
                    }
                }
                if filled == head.len() {
                    break filled;
                }
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => 0,
        Err(source) => {
            return Err(DatabaseKeyError::Read {
                path: db.to_owned(),
                source,
            });
        }
    };
    let head = &head[..read];
    if head.is_empty() {
        let key = if path.exists() {
            SecretKey::load(&path)?
        } else {
            let key = SecretKey::create(&path)?;
            tracing::info!(path = %path.display(), "created the database key; back it up");
            key
        };
        return Ok(Some(key));
    }
    if head.starts_with(ENCRYPTED_MAGIC) {
        if !path.exists() {
            return Err(DatabaseKeyError::Missing {
                path,
                db: db.to_owned(),
            });
        }
        return Ok(Some(SecretKey::load(&path)?));
    }
    if head.starts_with(PLAIN_MAGIC) {
        tracing::warn!(
            db = %db.display(),
            "the database isn't encrypted at rest, as it was made before NoFlex encrypted its \
             database"
        );
        return Ok(None);
    }
    Err(DatabaseKeyError::Unrecognized { db: db.to_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_database_gets_a_key_and_keeps_needing_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("noflex.db");
        let made = database_key(dir.path(), &db).expect("new").expect("a key");
        assert_eq!(
            database_key(dir.path(), &db)
                .expect("again")
                .expect("same key")
                .as_bytes(),
            made.as_bytes(),
            "a database not yet written keeps the key made for it"
        );

        std::fs::write(&db, b"Turso\0\x03\0rest of the page").expect("write");
        assert!(database_key(dir.path(), &db).expect("encrypted").is_some());
        std::fs::remove_file(dir.path().join(KEY_FILE)).expect("lose the key");
        assert!(matches!(
            database_key(dir.path(), &db),
            Err(DatabaseKeyError::Missing { .. })
        ));
    }

    #[test]
    fn an_unencrypted_database_opens_without_a_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("noflex.db");
        std::fs::write(&db, b"SQLite format 3\0and the rest").expect("write");
        assert!(database_key(dir.path(), &db).expect("plain").is_none());
        assert!(!dir.path().join(KEY_FILE).exists());

        std::fs::write(&db, b"not a database at all").expect("write");
        assert!(matches!(
            database_key(dir.path(), &db),
            Err(DatabaseKeyError::Unrecognized { .. })
        ));
    }
}
