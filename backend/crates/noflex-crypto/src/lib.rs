// SPDX-License-Identifier: AGPL-3.0-only

//! Envelope encryption at rest.
//!
//! A server key file holds the key-encryption key ([`SecretKey`]), which
//! wraps each user's data key ([`wrap_key`]). Every file is sealed under its
//! own key, derived from a data key, the file's id and a fresh salt, as a
//! stream of fixed-size XChaCha20-Poly1305 segments ([`EncryptingWriter`]). A
//! reader decrypts only the segments a read touches
//! ([`DecryptingReader`]), so seeking into a video costs no more than
//! reading the bytes it needs, and a truncated, reordered or altered file
//! fails to open rather than reading short.
//!
//! A key can also be wrapped under a passphrase
//! ([`wrap_key_with_passphrase`]), for what only its owner may open.

mod key;
mod passphrase;
mod stream;

pub use key::{SecretKey, unwrap_key, wrap_key};
pub use passphrase::{PassphraseCost, unwrap_key_with_passphrase, wrap_key_with_passphrase};
pub use stream::{
    DecryptingReader, EncryptingWriter, HEADER_LEN, SEGMENT_LEN, TAG_LEN, plaintext_len,
    resume_point, resume_point_in,
};

/// What can go wrong reading or writing encrypted data.
#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    /// A key file couldn't be read or written.
    #[error("key file {path}: {source}")]
    KeyFile {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A key file isn't exactly one key long.
    #[error("key file {path} holds {actual} bytes, not a {expected}-byte key")]
    KeyFileLength {
        path: std::path::PathBuf,
        expected: usize,
        actual: usize,
    },
    /// A key file is readable by others and couldn't be made private.
    #[error("key file {path} is readable by others (mode {mode:o}) and can't be made private")]
    KeyFilePermissions { path: std::path::PathBuf, mode: u32 },
    /// The operating system had no randomness to give.
    #[error("no randomness available: {0}")]
    Randomness(String),
    /// A wrapped key was made under another key or context, or altered.
    #[error("a wrapped key doesn't open under this key")]
    Unwrap,
    /// Ciphertext isn't in this crate's format, or doesn't authenticate.
    #[error("encrypted data is damaged or was sealed under another key")]
    Corrupt,
}

impl From<CryptoError> for std::io::Error {
    fn from(error: CryptoError) -> Self {
        std::io::Error::new(std::io::ErrorKind::InvalidData, error)
    }
}

fn random<const N: usize>() -> Result<[u8; N], CryptoError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|e| CryptoError::Randomness(e.to_string()))?;
    Ok(bytes)
}
