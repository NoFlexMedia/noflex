// SPDX-License-Identifier: AGPL-3.0-only

//! Encrypting the database at rest, or stopping, at an administrator's
//! request.
//!
//! `setDatabaseEncryption` only records the request, in a marker in the data
//! folder, and restarts. Every start checks for it before the database
//! opens ([`apply_request`]) and copies the database into a new file sealed
//! the other way, beside it, which replaces it only once it's complete,
//! checked and synced. The key changes only after that: a fresh one is made
//! before an encrypting copy but takes `database.key`'s name only once the
//! encrypted file is in place, and a decrypted database's key is removed
//! only once the plain file is. A failure anywhere before the swap leaves the
//! database and its key as they were.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use noflex_crypto::SecretKey;
use noflex_graphql::database_encryption::{DatabaseEncryption, DatabaseEncryptionService};
use noflex_storage_turso::{copy_database, side_files};
use tokio::sync::Notify;

use crate::database_key::{DatabaseState, KEY_FILE, existing_key};

/// Left in the data folder while a change waits for the next start, holding
/// what to make the database: [`ENCRYPTED`] or [`PLAIN`].
pub const REQUEST_FILE: &str = ".noflex-database-encryption";
/// Why the last change failed, for `databaseEncryption.lastError`.
pub const ERROR_FILE: &str = ".noflex-database-encryption-error";
/// An encrypting copy's key until the copy takes the database's place.
const STAGED_KEY_FILE: &str = "database.key.new";
/// The copy, beside the database so replacing it is a rename.
const COPY_FILE: &str = "noflex-converting.db";

const ENCRYPTED: &str = "encrypted";
const PLAIN: &str = "plain";

/// What the next start makes the database, if a change is waiting.
///
/// # Errors
/// When the marker can't be read or says neither.
pub fn requested(data_dir: &Path) -> io::Result<Option<bool>> {
    match fs::read_to_string(data_dir.join(REQUEST_FILE)) {
        Ok(text) => match text.trim() {
            ENCRYPTED => Ok(Some(true)),
            PLAIN => Ok(Some(false)),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{REQUEST_FILE} says {other:?}"),
            )),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn last_error(data_dir: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(data_dir.join(ERROR_FILE)) {
        Ok(text) => Ok(Some(text.trim().to_owned()).filter(|text| !text.is_empty())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Makes the change [`requested`] says, if any, before anything opens the
/// database at `db` in `data_dir`. Takes as long as copying the database.
///
/// Never fails: a change that can't be made leaves the database and its key
/// as they were, is logged, is recorded for `lastError`, and isn't tried
/// again until asked. One that stopped after the swap, which only its key
/// had left to follow, is finished at the next start.
pub async fn apply_request(data_dir: &Path, db: &Path) {
    let encrypt = match requested(data_dir) {
        Ok(Some(encrypt)) => encrypt,
        Ok(None) => return,
        Err(error) => {
            tracing::error!(%error, "can't read the database encryption request; ignoring it");
            settle(
                data_dir,
                Some("The server couldn't read the request, so it changed nothing."),
            );
            return;
        }
    };
    let started = std::time::Instant::now();
    match change(data_dir, db, encrypt).await {
        Ok(()) => {
            tracing::info!(
                encrypted = encrypt,
                secs = started.elapsed().as_secs(),
                "database encryption changed"
            );
            settle(data_dir, None);
        }
        Err(Failure::Unchanged(error)) => {
            tracing::error!(
                error = format!("{error:#}"),
                encrypted = encrypt,
                "changing database encryption failed; the database and its key stay as they were"
            );
            settle(
                data_dir,
                Some(if encrypt {
                    "Encrypting the database failed, so it stayed unencrypted. The server's log \
                     says why."
                } else {
                    "Decrypting the database failed, so it stayed encrypted. The server's log \
                     says why."
                }),
            );
        }
        Err(Failure::Unfinished(error)) => {
            tracing::error!(
                error = format!("{error:#}"),
                encrypted = encrypt,
                "the database was changed but its key wasn't; the next start finishes it"
            );
        }
    }
}

/// Clears the request and records how it went. Logged only: a marker left
/// behind makes the next start try again, which it can.
fn settle(data_dir: &Path, failure: Option<&str>) {
    let recorded = match failure {
        Some(message) => write_synced(&data_dir.join(ERROR_FILE), message.as_bytes()),
        None => remove(&data_dir.join(ERROR_FILE)),
    };
    if let Err(error) = recorded.and_then(|()| remove(&data_dir.join(REQUEST_FILE))) {
        tracing::error!(%error, "can't clear the database encryption request");
    }
}

#[derive(Debug)]
enum Failure {
    /// The database and its key are as they were.
    Unchanged(anyhow::Error),
    /// The database was replaced, but its key not yet changed to match.
    Unfinished(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(error: E) -> Self {
        Self::Unchanged(error.into())
    }
}

async fn change(data_dir: &Path, db: &Path, encrypt: bool) -> Result<(), Failure> {
    let key_file = data_dir.join(KEY_FILE);
    let staged = data_dir.join(STAGED_KEY_FILE);
    match (DatabaseState::of(db)?, encrypt) {
        (DatabaseState::New, _) => {
            tracing::info!("no database yet, so the configuration decides how it's made");
            Ok(())
        }
        // A change that stopped after the swap: only the key is left to do.
        (DatabaseState::Encrypted, true) => {
            if staged.exists() {
                promote(&staged, &key_file).map_err(Failure::Unfinished)?;
            }
            Ok(())
        }
        (DatabaseState::Plain, false) => {
            retire(&key_file)
                .and_then(|()| sync_dir(data_dir))
                .map_err(|error| Failure::Unfinished(error.into()))?;
            Ok(())
        }
        (DatabaseState::Plain, true) => {
            remove(&staged)?;
            let key = SecretKey::create(&staged)?;
            if let Err(failure) = replace(data_dir, db, None, Some(key.as_bytes())).await {
                if matches!(failure, Failure::Unchanged(_))
                    && let Err(error) = remove(&staged)
                {
                    tracing::warn!(%error, "can't remove the unused database key");
                }
                return Err(failure);
            }
            promote(&staged, &key_file).map_err(Failure::Unfinished)
        }
        (DatabaseState::Encrypted, false) => {
            let key = existing_key(data_dir, db)?;
            replace(data_dir, db, Some(key.as_bytes()), None).await?;
            retire(&key_file)
                .and_then(|()| sync_dir(data_dir))
                .map_err(|error| Failure::Unfinished(error.into()))
        }
    }
}

/// Puts a copy of `db` sealed under `to` (plain without) in its place.
async fn replace(
    data_dir: &Path,
    db: &Path,
    from: Option<&[u8; 32]>,
    to: Option<&[u8; 32]>,
) -> Result<(), Failure> {
    let copy = data_dir.join(COPY_FILE);
    remove_database(&copy)?;
    let copied = async {
        copy_database(db, from, &copy, to).await?;
        // Kept as private as the database it replaces.
        fs::set_permissions(&copy, fs::metadata(db)?.permissions())?;
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&copy)?
            .sync_all()?;
        // The copy's own are what checking it left; it's whole without them.
        for side in side_files(&copy) {
            remove(&side)?;
        }
        // Empty, as the copy checkpointed the database: they'd be read as
        // the new file's otherwise.
        for side in side_files(db) {
            remove(&side)?;
        }
        anyhow::Ok(())
    }
    .await
    .and_then(|()| Ok(fs::rename(&copy, db)?));
    if let Err(error) = copied {
        if let Err(error) = remove_database(&copy) {
            tracing::warn!(%error, path = %copy.display(), "can't remove the unfinished copy");
        }
        return Err(Failure::Unchanged(error));
    }
    sync_dir(data_dir).map_err(|error| Failure::Unfinished(error.into()))
}

/// Gives the staged key `database.key`'s name.
fn promote(staged: &Path, key_file: &Path) -> anyhow::Result<()> {
    fs::rename(staged, key_file)?;
    sync_dir(key_file.parent().unwrap_or(Path::new(".")))?;
    tracing::info!(path = %key_file.display(), "the database is encrypted with a new key; back it up");
    Ok(())
}

fn remove_database(db: &Path) -> io::Result<()> {
    remove(db)?;
    side_files(db).iter().try_for_each(|side| remove(side))
}

/// Takes the key out of use without losing it: backups made while the
/// database was encrypted still open with it. It's renamed
/// `database.key.retired-<unix seconds>`, so a second retirement doesn't
/// overwrite the first. One that's gone already is fine.
fn retire(key_file: &Path) -> io::Result<()> {
    if !key_file.exists() {
        return Ok(());
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let mut retired = key_file.with_file_name(format!("{KEY_FILE}.retired-{stamp}"));
    let mut n = 1;
    while retired.exists() {
        retired = key_file.with_file_name(format!("{KEY_FILE}.retired-{stamp}-{n}"));
        n += 1;
    }
    fs::rename(key_file, &retired)?;
    tracing::info!(path = %retired.display(), "the database key is retired; backups made while encrypted need it");
    Ok(())
}

/// Removes `path`; one that's gone already is fine.
fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Writes `path` whole or not at all: to a temporary file, synced, then
/// renamed over it.
fn write_synced(path: &Path, contents: &[u8]) -> io::Result<()> {
    use std::io::Write as _;

    let dir = path.parent().unwrap_or(Path::new("."));
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    let mut file = fs::File::create(&temp)?;
    file.write_all(contents)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, path)?;
    sync_dir(dir)
}

/// Makes renames and removals in `dir` durable. Windows has no handle to a
/// folder to sync, and its renames are journaled.
fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// The server's [`DatabaseEncryptionService`], for one run of it.
pub struct ServerDatabaseEncryption {
    data_dir: PathBuf,
    encrypted: bool,
    restart: Arc<Notify>,
    /// Serializes requests, so two administrators leave one marker.
    writing: Mutex<()>,
}

impl ServerDatabaseEncryption {
    /// `encrypted` is whether this run opened the database with a key;
    /// `restart` is what the serve loop waits on.
    pub fn new(data_dir: PathBuf, encrypted: bool, restart: Arc<Notify>) -> Self {
        Self {
            data_dir,
            encrypted,
            restart,
            writing: Mutex::new(()),
        }
    }
}

impl DatabaseEncryptionService for ServerDatabaseEncryption {
    fn status(&self) -> io::Result<DatabaseEncryption> {
        Ok(DatabaseEncryption {
            encrypted: self.encrypted,
            pending: requested(&self.data_dir)?,
            last_error: last_error(&self.data_dir)?,
        })
    }

    fn request(&self, encrypted: bool) -> io::Result<DatabaseEncryption> {
        let _writing = self
            .writing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let marker = self.data_dir.join(REQUEST_FILE);
        if encrypted == self.encrypted {
            remove(&marker)?;
        } else {
            let state = if encrypted { ENCRYPTED } else { PLAIN };
            write_synced(&marker, state.as_bytes())?;
        }
        remove(&self.data_dir.join(ERROR_FILE))?;
        self.status()
    }

    fn restart(&self) {
        self.restart.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use noflex_core::{UserId, UserRole};
    use noflex_storage::{Storage, domain::User};
    use noflex_storage_turso::{TursoOptions, TursoStore};
    use time::OffsetDateTime;

    use super::*;
    use crate::database_key::database_key;

    fn someone() -> User {
        User {
            id: UserId::new(),
            username: "henrietta-recognisable".into(),
            display_name: None,
            password_hash: "argon2id$placeholder".into(),
            is_admin: true,
            role: UserRole::User,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        }
    }

    /// A start, as `main.rs` makes it: the request carried out, then the
    /// database opened with whatever key it now needs.
    async fn start(dir: &Path) -> (TursoStore, ServerDatabaseEncryption) {
        let db = dir.join("noflex.db");
        apply_request(dir, &db).await;
        let key = database_key(dir, &db, true).expect("key");
        let store = TursoStore::open_with_options(
            &db,
            TursoOptions {
                encryption_key: key.as_ref().map(|key| *key.as_bytes()),
                ..TursoOptions::default()
            },
        )
        .await
        .expect("open");
        store.migrate().await.expect("migrate");
        let service =
            ServerDatabaseEncryption::new(dir.to_owned(), key.is_some(), Arc::new(Notify::new()));
        (store, service)
    }

    async fn plain_database(dir: &Path) -> User {
        let store = TursoStore::open(dir.join("noflex.db"))
            .await
            .expect("create");
        store.migrate().await.expect("migrate");
        let user = someone();
        store.upsert_user(&user).await.expect("user");
        user
    }

    async fn reads(store: &TursoStore, user: &User) {
        let found = store.get_user(user.id).await.expect("read");
        assert_eq!(
            found.map(|found| found.username),
            Some(user.username.clone())
        );
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| {
                !name.starts_with("noflex.db")
                    && !name.starts_with("database.key.retired-")
                    && name != KEY_FILE
                    && name != ERROR_FILE
            })
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_database_is_encrypted_and_decrypted_with_everything_in_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dir = dir.path();
        let user = plain_database(dir).await;
        let (store, service) = start(dir).await;
        reads(&store, &user).await;
        assert_eq!(
            service.status().expect("status"),
            DatabaseEncryption {
                encrypted: false,
                pending: None,
                last_error: None
            }
        );
        assert!(!dir.join(KEY_FILE).exists());

        let asked = service.request(true).expect("ask");
        assert_eq!(asked.pending, Some(true));
        drop(store);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(dir.join("noflex.db"), fs::Permissions::from_mode(0o600))
                .expect("chmod");
        }
        let (store, service) = start(dir).await;
        reads(&store, &user).await;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(dir.join("noflex.db"))
                .expect("meta")
                .permissions()
                .mode();
            assert_eq!(
                mode & 0o777,
                0o600,
                "as private as the database it replaced"
            );
        }
        assert_eq!(
            service.status().expect("status"),
            DatabaseEncryption {
                encrypted: true,
                pending: None,
                last_error: None
            }
        );
        assert_eq!(
            DatabaseState::of(&dir.join("noflex.db")).expect("state"),
            DatabaseState::Encrypted
        );
        assert!(dir.join(KEY_FILE).exists(), "the new key took its place");
        assert!(leftovers(dir).is_empty(), "{:?}", leftovers(dir));

        service.request(false).expect("ask");
        drop(store);
        let (store, service) = start(dir).await;
        reads(&store, &user).await;
        assert!(!service.status().expect("status").encrypted);
        assert_eq!(
            DatabaseState::of(&dir.join("noflex.db")).expect("state"),
            DatabaseState::Plain
        );
        assert!(
            !dir.join(KEY_FILE).exists(),
            "the key goes with the encryption"
        );
        assert!(
            fs::read_dir(dir).expect("dir").any(|entry| entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .starts_with("database.key.retired-")),
            "kept aside for backups made while encrypted"
        );
        assert!(leftovers(dir).is_empty(), "{:?}", leftovers(dir));
    }

    #[tokio::test]
    async fn asking_for_what_it_is_cancels_a_waiting_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dir = dir.path();
        plain_database(dir).await;
        let service = ServerDatabaseEncryption::new(dir.to_owned(), false, Arc::new(Notify::new()));
        assert_eq!(service.request(true).expect("ask").pending, Some(true));
        assert_eq!(service.request(false).expect("cancel").pending, None);
        assert!(!dir.join(REQUEST_FILE).exists());
        let before = fs::read(dir.join("noflex.db")).expect("read");
        apply_request(dir, &dir.join("noflex.db")).await;
        assert_eq!(fs::read(dir.join("noflex.db")).expect("read"), before);
    }

    #[tokio::test]
    async fn a_failed_decryption_leaves_the_database_and_its_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dir = dir.path();
        let user = plain_database(dir).await;
        ServerDatabaseEncryption::new(dir.to_owned(), false, Arc::new(Notify::new()))
            .request(true)
            .expect("ask");
        let (store, service) = start(dir).await;
        service.request(false).expect("ask");
        drop(store);

        // A key that isn't the database's can't read it to copy.
        let key = fs::read(dir.join(KEY_FILE)).expect("key");
        let wrong = SecretKey::generate().expect("key");
        fs::write(dir.join(KEY_FILE), wrong.as_bytes()).expect("swap the key");
        let db = dir.join("noflex.db");
        let before = fs::read(&db).expect("read");
        apply_request(dir, &db).await;
        assert_eq!(
            fs::read(&db).expect("read"),
            before,
            "the database as it was"
        );
        assert_eq!(
            fs::read(dir.join(KEY_FILE)).expect("key"),
            wrong.as_bytes(),
            "the key as it was"
        );
        assert!(leftovers(dir).is_empty(), "{:?}", leftovers(dir));

        fs::write(dir.join(KEY_FILE), &key).expect("put the key back");
        let (store, service) = start(dir).await;
        reads(&store, &user).await;
        let status = service.status().expect("status");
        assert!(status.encrypted);
        assert_eq!(status.pending, None, "not tried again at every start");
        assert!(status.last_error.is_some());
        assert!(
            service.request(false).expect("ask").last_error.is_none(),
            "asking again clears the failure"
        );
    }

    #[tokio::test]
    async fn a_failed_encryption_makes_no_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dir = dir.path();
        let user = plain_database(dir).await;
        let db = dir.join("noflex.db");
        ServerDatabaseEncryption::new(dir.to_owned(), false, Arc::new(Notify::new()))
            .request(true)
            .expect("ask");
        // Something in the copy's way that isn't ours to remove.
        fs::create_dir(dir.join(COPY_FILE)).expect("block");
        fs::write(dir.join(COPY_FILE).join("keep"), b"x").expect("block");
        let (store, service) = start(dir).await;
        reads(&store, &user).await;
        drop(store);
        assert!(!dir.join(KEY_FILE).exists());
        assert!(!dir.join(STAGED_KEY_FILE).exists());
        assert_eq!(DatabaseState::of(&db).expect("state"), DatabaseState::Plain);
        let status = service.status().expect("status");
        assert!(!status.encrypted);
        assert_eq!(status.pending, None);
        assert!(status.last_error.is_some());
    }
}
