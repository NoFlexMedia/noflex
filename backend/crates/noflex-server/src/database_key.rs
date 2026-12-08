// SPDX-License-Identifier: AGPL-3.0-only

//! The key the database is encrypted with, `database.key` beside it.
//!
//! A new database is made encrypted, with a fresh key, unless the
//! configuration says otherwise (`database_encryption`), and opens only with
//! that key from then on. An unencrypted one opens as it is. An
//! administrator changes which it is at a start
//! ([`crate::database_encryption`]).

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

/// What's at the database's path, by its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseState {
    /// Missing or empty: the next open makes it.
    New,
    Plain,
    Encrypted,
}

impl DatabaseState {
    /// Reads `db`'s first bytes.
    ///
    /// # Errors
    /// [`DatabaseKeyError::Unrecognized`] when it starts as neither kind of
    /// database; [`DatabaseKeyError::Read`] when it can't be read.
    pub fn of(db: &Path) -> Result<Self, DatabaseKeyError> {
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
            Ok(Self::New)
        } else if head.starts_with(ENCRYPTED_MAGIC) {
            Ok(Self::Encrypted)
        } else if head.starts_with(PLAIN_MAGIC) {
            Ok(Self::Plain)
        } else {
            Err(DatabaseKeyError::Unrecognized { db: db.to_owned() })
        }
    }
}

/// The key `db`, encrypted, opens with: the key file's in `data_dir`.
///
/// # Errors
/// [`DatabaseKeyError::Missing`] when the key file is gone.
pub fn existing_key(data_dir: &Path, db: &Path) -> Result<SecretKey, DatabaseKeyError> {
    let path = data_dir.join(KEY_FILE);
    if !path.exists() {
        return Err(DatabaseKeyError::Missing {
            path,
            db: db.to_owned(),
        });
    }
    Ok(SecretKey::load(&path)?)
}

/// The key to open `db` with, from `data_dir`: for a new database, the key
/// file's (made now if there's none) when `encrypt_new`, else none; the key
/// file's for an encrypted one; none for an unencrypted one.
///
/// # Errors
/// [`DatabaseKeyError::Missing`] when the database is encrypted and the key
/// file is gone: making a new key would leave the database unreadable.
pub fn database_key(
    data_dir: &Path,
    db: &Path,
    encrypt_new: bool,
) -> Result<Option<SecretKey>, DatabaseKeyError> {
    match DatabaseState::of(db)? {
        DatabaseState::New if encrypt_new => {
            let path = data_dir.join(KEY_FILE);
            let key = if path.exists() {
                SecretKey::load(&path)?
            } else {
                let key = SecretKey::create(&path)?;
                tracing::info!(path = %path.display(), "created the database key; back it up");
                key
            };
            Ok(Some(key))
        }
        DatabaseState::New => {
            tracing::warn!(
                db = %db.display(),
                "making the database unencrypted, as the configuration says"
            );
            Ok(None)
        }
        DatabaseState::Encrypted => existing_key(data_dir, db).map(Some),
        DatabaseState::Plain => {
            tracing::warn!(
                db = %db.display(),
                "the database isn't encrypted at rest; an administrator can encrypt it"
            );
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_database_gets_a_key_and_keeps_needing_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("noflex.db");
        let made = database_key(dir.path(), &db, true)
            .expect("new")
            .expect("a key");
        assert_eq!(
            database_key(dir.path(), &db, true)
                .expect("again")
                .expect("same key")
                .as_bytes(),
            made.as_bytes(),
            "a database not yet written keeps the key made for it"
        );

        std::fs::write(&db, b"Turso\0\x03\0rest of the page").expect("write");
        assert!(
            database_key(dir.path(), &db, true)
                .expect("encrypted")
                .is_some()
        );
        std::fs::remove_file(dir.path().join(KEY_FILE)).expect("lose the key");
        assert!(matches!(
            database_key(dir.path(), &db, true),
            Err(DatabaseKeyError::Missing { .. })
        ));
    }

    #[test]
    fn a_new_database_is_made_plain_when_the_configuration_says() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("noflex.db");
        assert!(database_key(dir.path(), &db, false).expect("new").is_none());
        assert!(!dir.path().join(KEY_FILE).exists());
    }

    #[test]
    fn an_unencrypted_database_opens_without_a_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("noflex.db");
        std::fs::write(&db, b"SQLite format 3\0and the rest").expect("write");
        assert!(
            database_key(dir.path(), &db, true)
                .expect("plain")
                .is_none()
        );
        assert!(!dir.path().join(KEY_FILE).exists());

        std::fs::write(&db, b"not a database at all").expect("write");
        assert!(matches!(
            database_key(dir.path(), &db, true),
            Err(DatabaseKeyError::Unrecognized { .. })
        ));
    }
}
