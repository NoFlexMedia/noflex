// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use noflex_core::LibraryId;
use noflex_crypto::{CryptoError, SecretKey, unwrap_key, wrap_key};
use noflex_storage::{Storage, StorageError};

/// The server's key file, beside `jwt.key` in the data folder.
pub const KEY_FILE: &str = "photos.key";

#[derive(Debug, thiserror::Error)]
pub enum PhotoKeyError {
    /// Photos were sealed under a key the data folder no longer has.
    #[error(
        "{path} is missing, but Photos libraries or Locked Folders were encrypted with it; \
         restore it from a backup (photos can't be read without it)"
    )]
    Missing { path: PathBuf },
    #[error(transparent)]
    Crypto(#[from] CryptoError),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// The server's key-encryption key and the data keys it opens.
///
/// The key file is made the first time a library needs a key, not at
/// start, so a server that never stores a photo never has one to lose.
pub struct PhotoKeys {
    path: PathBuf,
    storage: Arc<dyn Storage>,
    kek: Mutex<Option<SecretKey>>,
    opened: Mutex<HashMap<LibraryId, SecretKey>>,
}

impl std::fmt::Debug for PhotoKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhotoKeys")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl PhotoKeys {
    /// Read `photos.key` from `data_dir` if it's there.
    ///
    /// # Errors
    /// [`PhotoKeyError::Missing`] when it isn't, but some library's data key
    /// was wrapped under it or some Locked Folder's passphrase peppered with
    /// it: carrying on would make a new key and leave every photo, or the
    /// folder, unreadable. Otherwise the key file couldn't be read.
    pub async fn open(data_dir: &Path, storage: Arc<dyn Storage>) -> Result<Self, PhotoKeyError> {
        let path = data_dir.join(KEY_FILE);
        let kek = if path.exists() {
            Some(SecretKey::load(&path)?)
        } else if storage.photos_key_in_use().await? {
            return Err(PhotoKeyError::Missing { path });
        } else {
            None
        };
        Ok(Self {
            path,
            storage,
            kek: Mutex::new(kek),
            opened: Mutex::new(HashMap::new()),
        })
    }

    /// Where the key file is, or will be once a library needs it.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The server's key as it is now, for backing up; `None` until a
    /// library has needed one.
    pub fn current(&self) -> Option<SecretKey> {
        self.kek.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The server's key, made now if no library has needed one yet.
    ///
    /// # Errors
    /// The key file couldn't be read or written.
    pub fn server_key(&self) -> Result<SecretKey, PhotoKeyError> {
        self.kek()
    }

    fn kek(&self) -> Result<SecretKey, PhotoKeyError> {
        let mut kek = self.kek.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(key) = kek.as_ref() {
            return Ok(key.clone());
        }
        let key = match SecretKey::create(&self.path) {
            Ok(key) => {
                tracing::info!(path = %self.path.display(), "created the Photos key; back it up");
                key
            }
            // Another server process sharing the folder got there first.
            Err(CryptoError::KeyFile { source, .. })
                if source.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                SecretKey::load(&self.path)?
            }
            Err(error) => return Err(error.into()),
        };
        *kek = Some(key.clone());
        Ok(key)
    }

    /// `library`'s data key, made and stored the first time it's asked for.
    ///
    /// # Errors
    /// The key file or the library's row couldn't be read or written, or the
    /// stored key doesn't open under the server's key.
    pub async fn data_key(&self, library: LibraryId) -> Result<SecretKey, PhotoKeyError> {
        if let Some(key) = self
            .opened
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&library)
        {
            return Ok(key.clone());
        }
        // Names what's wrapped and whose, so a wrapped key opens only in
        // its own library's row.
        let context = [
            b"noflex photos library key\0".as_slice(),
            library.into_uuid().as_bytes(),
        ]
        .concat();
        let kek = self.kek()?;
        let wrapped = match self.storage.photo_library_key(library).await? {
            Some(wrapped) => wrapped,
            None => {
                let fresh = wrap_key(&kek, &SecretKey::generate()?, &context)?;
                self.storage.init_photo_library_key(library, &fresh).await?
            }
        };
        let key = unwrap_key(&kek, &wrapped, &context)?;
        self.opened
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(library, key.clone());
        Ok(key)
    }
}
