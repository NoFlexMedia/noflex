// SPDX-License-Identifier: AGPL-3.0-only

use std::{io::Write as _, path::Path};

use chacha20poly1305::{
    KeyInit as _, XChaCha20Poly1305, XNonce,
    aead::{Aead as _, Payload},
};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize as _;

use crate::{CryptoError, random};

/// A 256-bit key, wiped from memory when dropped and never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretKey([u8; SecretKey::LEN]);

impl Drop for SecretKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretKey(..)")
    }
}

/// Leads a wrapped key, so a later format can tell itself apart.
const WRAP_VERSION: u8 = 1;
const NONCE_LEN: usize = 24;

impl SecretKey {
    /// Bytes in a key.
    pub const LEN: usize = 32;

    /// A fresh key from the operating system's randomness.
    ///
    /// # Errors
    /// [`CryptoError::Randomness`] when the OS has none to give.
    pub fn generate() -> Result<Self, CryptoError> {
        Ok(Self(random()?))
    }

    pub fn from_bytes(bytes: [u8; Self::LEN]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; Self::LEN] {
        &self.0
    }

    /// A value that names this key without giving it away, to store beside
    /// what's sealed under it and tell later whether a key in hand is that
    /// one. A one-way derivation: it opens nothing.
    pub fn check_value(&self) -> [u8; Self::LEN] {
        let mut out = [0u8; Self::LEN];
        // 32 bytes is within HKDF-SHA256's limit, so expanding can't fail.
        let _ = Hkdf::<Sha256>::new(None, &self.0).expand(b"noflex/key-check/v1", &mut out);
        out
    }

    /// Read the key at `path`, tightening it to owner-only first where
    /// others could read it.
    ///
    /// # Errors
    /// [`CryptoError::KeyFile`] when it can't be read, including when it
    /// doesn't exist; [`CryptoError::KeyFileLength`] when it isn't one key
    /// long; [`CryptoError::KeyFilePermissions`] when others can read it
    /// and it isn't ours to fix.
    pub fn load(path: &Path) -> Result<Self, CryptoError> {
        restrict_permissions(path)?;
        let mut bytes = std::fs::read(path).map_err(|source| CryptoError::KeyFile {
            path: path.to_owned(),
            source,
        })?;
        let key =
            <[u8; Self::LEN]>::try_from(bytes.as_slice()).map_err(|_| CryptoError::KeyFileLength {
                path: path.to_owned(),
                expected: Self::LEN,
                actual: bytes.len(),
            });
        bytes.zeroize();
        key.map(Self)
    }

    /// Write a fresh key to `path`, which must not exist yet. The key goes
    /// to an owner-only temporary file, is synced, and is renamed into
    /// place, so a crash never leaves a short key behind.
    ///
    /// # Errors
    /// [`CryptoError::KeyFile`] when `path` exists or can't be written.
    pub fn create(path: &Path) -> Result<Self, CryptoError> {
        let io = |source| CryptoError::KeyFile {
            path: path.to_owned(),
            source,
        };
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).map_err(io)?;
        if path.exists() {
            return Err(io(std::io::Error::from(std::io::ErrorKind::AlreadyExists)));
        }
        let key = Self::generate()?;
        let temp = dir.join(format!(".{}.tmp", hex_suffix(&random::<8>()?)));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let written = options
            .open(&temp)
            .and_then(|mut file| {
                file.write_all(key.as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| std::fs::hard_link(&temp, path));
        let _ = std::fs::remove_file(&temp);
        written.map_err(io)?;
        // Persist the new directory entry, or a crash could undo it after
        // the key was already used to seal something.
        #[cfg(unix)]
        std::fs::File::open(dir)
            .and_then(|dir| dir.sync_all())
            .map_err(io)?;
        Ok(key)
    }
}

fn hex_suffix(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> Result<(), CryptoError> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let mode = std::fs::metadata(path)
        .map_err(|source| CryptoError::KeyFile {
            path: path.to_owned(),
            source,
        })?
        .mode()
        & 0o777;
    if mode & 0o077 == 0 {
        return Ok(());
    }
    // Only the file's owner (or root) can chmod it, which is exactly when
    // it's ours to fix; anyone else's key stays an error.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|_| {
        CryptoError::KeyFilePermissions {
            path: path.to_owned(),
            mode,
        }
    })?;
    tracing::warn!(
        path = %path.display(),
        mode = format_args!("{mode:o}"),
        "key file was readable by others; tightened to 0600"
    );
    Ok(())
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) -> Result<(), CryptoError> {
    Ok(())
}

/// Seal `key` under `kek` with XChaCha20-Poly1305 and a random nonce, bound
/// to `context`, so it opens only under the same key-encryption key and
/// context. `context` should name what the key is and whose (a label and
/// the owning row's id), so a wrapped key can't be swapped between rows.
///
/// # Errors
/// [`CryptoError::Randomness`] when the OS has no randomness for the nonce.
pub fn wrap_key(kek: &SecretKey, key: &SecretKey, context: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let nonce = random::<NONCE_LEN>()?;
    let sealed = XChaCha20Poly1305::new(kek.as_bytes().into())
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: key.as_bytes(),
                aad: &aad(context),
            },
        )
        .map_err(|_| CryptoError::Corrupt)?;
    let mut out = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
    out.push(WRAP_VERSION);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Open a key [`wrap_key`] sealed.
///
/// # Errors
/// [`CryptoError::Unwrap`] when `wrapped` was sealed under another key or
/// context, or has been altered.
pub fn unwrap_key(
    kek: &SecretKey,
    wrapped: &[u8],
    context: &[u8],
) -> Result<SecretKey, CryptoError> {
    let (&version, rest) = wrapped.split_first().ok_or(CryptoError::Unwrap)?;
    if version != WRAP_VERSION || rest.len() < NONCE_LEN {
        return Err(CryptoError::Unwrap);
    }
    let (nonce, sealed) = rest.split_at(NONCE_LEN);
    let nonce = XNonce::try_from(nonce).map_err(|_| CryptoError::Unwrap)?;
    let mut opened = XChaCha20Poly1305::new(kek.as_bytes().into())
        .decrypt(
            &nonce,
            Payload {
                msg: sealed,
                aad: &aad(context),
            },
        )
        .map_err(|_| CryptoError::Unwrap)?;
    let key = <[u8; SecretKey::LEN]>::try_from(opened.as_slice()).map_err(|_| CryptoError::Unwrap);
    opened.zeroize();
    key.map(SecretKey)
}

fn aad(context: &[u8]) -> Vec<u8> {
    let mut aad = b"noflex/wrap/v1\0".to_vec();
    aad.extend_from_slice(context);
    aad
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrapped_key_opens_only_under_its_key_and_context() {
        let kek = SecretKey::generate().unwrap();
        let key = SecretKey::generate().unwrap();
        let wrapped = wrap_key(&kek, &key, b"user-a").unwrap();
        assert_eq!(unwrap_key(&kek, &wrapped, b"user-a").unwrap(), key);
        assert!(unwrap_key(&kek, &wrapped, b"user-b").is_err());
        let other = SecretKey::generate().unwrap();
        assert!(unwrap_key(&other, &wrapped, b"user-a").is_err());
        let mut altered = wrapped.clone();
        *altered.last_mut().unwrap() ^= 1;
        assert!(unwrap_key(&kek, &altered, b"user-a").is_err());
        assert!(unwrap_key(&kek, &[], b"user-a").is_err());
        assert_ne!(
            wrapped,
            wrap_key(&kek, &key, b"user-a").unwrap(),
            "every wrap takes a fresh nonce"
        );
    }

    #[test]
    fn a_check_value_tells_keys_apart() {
        let key = SecretKey::generate().unwrap();
        assert_eq!(key.check_value(), key.clone().check_value());
        assert_ne!(
            key.check_value(),
            SecretKey::generate().unwrap().check_value()
        );
        assert_ne!(&key.check_value(), key.as_bytes());
    }

    #[test]
    fn a_key_file_is_created_once_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys").join("photos.key");
        let created = SecretKey::create(&path).unwrap();
        assert_eq!(SecretKey::load(&path).unwrap(), created);
        assert!(SecretKey::create(&path).is_err(), "never overwrites a key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            SecretKey::load(&path).unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "a readable key is tightened");
        }
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1,
            "no temporary file is left behind"
        );
        std::fs::write(&path, b"short").unwrap();
        assert!(matches!(
            SecretKey::load(&path),
            Err(CryptoError::KeyFileLength { actual: 5, .. })
        ));
        assert!(matches!(
            SecretKey::load(&dir.path().join("missing.key")),
            Err(CryptoError::KeyFile { .. })
        ));
    }

    #[test]
    fn a_key_never_prints() {
        let key = SecretKey::from_bytes([7; SecretKey::LEN]);
        assert_eq!(format!("{key:?}"), "SecretKey(..)");
    }
}
