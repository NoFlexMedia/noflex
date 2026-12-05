// SPDX-License-Identifier: AGPL-3.0-only

//! Keys wrapped under a passphrase.
//!
//! ```text
//! version 1 | m_cost u32 | t_cost u32 | p_cost u32 | salt[16] | wrap_key(..)
//! ```
//!
//! The wrapping key is Argon2id of the passphrase, keyed with a secret
//! pepper the caller holds apart from the wrapped key (the server's key
//! file): a copy of the database alone can't even start guessing. The cost
//! travels with the wrapped key, so a later default never strands one made
//! under an earlier.

use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize as _;

use crate::{CryptoError, SecretKey, random, unwrap_key, wrap_key};

const VERSION: u8 = 1;
const SALT_LEN: usize = 16;
const PREFIX_LEN: usize = 1 + 3 * 4 + SALT_LEN;

/// How hard deriving a key from a passphrase is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassphraseCost {
    /// Memory, in KiB.
    pub memory_kib: u32,
    /// Passes over that memory.
    pub iterations: u32,
    pub parallelism: u32,
}

impl PassphraseCost {
    /// 64 MiB and three passes: about a quarter of a second on a server
    /// core, well above OWASP's floor for Argon2id.
    pub const DEFAULT: Self = Self {
        memory_kib: 64 * 1024,
        iterations: 3,
        parallelism: 1,
    };

    /// The most memory a wrapped key may ask for, so a damaged or hostile
    /// row can't make the server allocate without bound.
    const MAX_MEMORY_KIB: u32 = 1024 * 1024;
    const MAX_ITERATIONS: u32 = 64;
    const MAX_PARALLELISM: u32 = 16;

    fn params(self) -> Result<Params, CryptoError> {
        if self.memory_kib > Self::MAX_MEMORY_KIB
            || self.iterations > Self::MAX_ITERATIONS
            || self.parallelism > Self::MAX_PARALLELISM
        {
            return Err(CryptoError::Unwrap);
        }
        Params::new(
            self.memory_kib,
            self.iterations,
            self.parallelism,
            Some(SecretKey::LEN),
        )
        .map_err(|_| CryptoError::Unwrap)
    }
}

fn wrapping_key(
    passphrase: &[u8],
    pepper: &SecretKey,
    salt: &[u8],
    cost: PassphraseCost,
) -> Result<SecretKey, CryptoError> {
    // The pepper argon2 takes is a secret of its own, not the server key
    // itself, so the one key never serves two purposes.
    let mut secret = [0u8; SecretKey::LEN];
    let _ =
        Hkdf::<Sha256>::new(None, pepper.as_bytes()).expand(b"noflex/passphrase/v1", &mut secret);
    let derived =
        Argon2::new_with_secret(&secret, Algorithm::Argon2id, Version::V0x13, cost.params()?)
            .map_err(|_| CryptoError::Unwrap)
            .and_then(|argon| {
                let mut out = [0u8; SecretKey::LEN];
                argon
                    .hash_password_into(passphrase, salt, &mut out)
                    .map_err(|_| CryptoError::Unwrap)?;
                let key = SecretKey::from_bytes(out);
                out.zeroize();
                Ok(key)
            });
    secret.zeroize();
    derived
}

/// Seal `key` under `passphrase` and `pepper`, bound to `context`.
///
/// Slow by design: run it off the async threads.
///
/// # Errors
/// [`CryptoError::Randomness`] when the OS has none for the salt;
/// [`CryptoError::Unwrap`] when `cost` is out of range.
pub fn wrap_key_with_passphrase(
    passphrase: &[u8],
    pepper: &SecretKey,
    key: &SecretKey,
    context: &[u8],
    cost: PassphraseCost,
) -> Result<Vec<u8>, CryptoError> {
    let salt = random::<SALT_LEN>()?;
    let wrapping = wrapping_key(passphrase, pepper, &salt, cost)?;
    let mut out = Vec::with_capacity(PREFIX_LEN + 64);
    out.push(VERSION);
    out.extend_from_slice(&cost.memory_kib.to_be_bytes());
    out.extend_from_slice(&cost.iterations.to_be_bytes());
    out.extend_from_slice(&cost.parallelism.to_be_bytes());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&wrap_key(&wrapping, key, &aad(&out, context))?);
    Ok(out)
}

/// Open a key [`wrap_key_with_passphrase`] sealed.
///
/// # Errors
/// [`CryptoError::Unwrap`] for a wrong passphrase, pepper or context, and
/// for a wrapped key that's been altered.
pub fn unwrap_key_with_passphrase(
    passphrase: &[u8],
    pepper: &SecretKey,
    wrapped: &[u8],
    context: &[u8],
) -> Result<SecretKey, CryptoError> {
    if wrapped.len() < PREFIX_LEN || wrapped[0] != VERSION {
        return Err(CryptoError::Unwrap);
    }
    let word = |at: usize| {
        u32::from_be_bytes([
            wrapped[at],
            wrapped[at + 1],
            wrapped[at + 2],
            wrapped[at + 3],
        ])
    };
    let cost = PassphraseCost {
        memory_kib: word(1),
        iterations: word(5),
        parallelism: word(9),
    };
    let (prefix, sealed) = wrapped.split_at(PREFIX_LEN);
    let wrapping = wrapping_key(passphrase, pepper, &prefix[13..], cost)?;
    unwrap_key(&wrapping, sealed, &aad(prefix, context))
}

/// The cost and salt are bound into the wrap, so lowering the cost in a
/// stored key fails to open rather than making guesses cheaper.
fn aad(prefix: &[u8], context: &[u8]) -> Vec<u8> {
    let mut aad = prefix.to_vec();
    aad.extend_from_slice(context);
    aad
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHEAP: PassphraseCost = PassphraseCost {
        memory_kib: 64,
        iterations: 1,
        parallelism: 1,
    };

    #[test]
    fn a_key_opens_only_with_its_passphrase_pepper_and_context() {
        let pepper = SecretKey::generate().unwrap();
        let key = SecretKey::generate().unwrap();
        let wrapped =
            wrap_key_with_passphrase(b"correct horse", &pepper, &key, b"lib", CHEAP).unwrap();
        assert_eq!(
            unwrap_key_with_passphrase(b"correct horse", &pepper, &wrapped, b"lib").unwrap(),
            key
        );
        assert!(matches!(
            unwrap_key_with_passphrase(b"correct horsf", &pepper, &wrapped, b"lib"),
            Err(CryptoError::Unwrap)
        ));
        let other = SecretKey::generate().unwrap();
        assert!(unwrap_key_with_passphrase(b"correct horse", &other, &wrapped, b"lib").is_err());
        assert!(unwrap_key_with_passphrase(b"correct horse", &pepper, &wrapped, b"other").is_err());
        assert!(unwrap_key_with_passphrase(b"correct horse", &pepper, &[], b"lib").is_err());
        assert_ne!(
            wrapped,
            wrap_key_with_passphrase(b"correct horse", &pepper, &key, b"lib", CHEAP).unwrap(),
            "every wrap takes a fresh salt"
        );
    }

    #[test]
    fn a_stored_cost_cant_be_lowered_or_inflated() {
        let pepper = SecretKey::generate().unwrap();
        let key = SecretKey::generate().unwrap();
        let cost = PassphraseCost {
            memory_kib: 128,
            ..CHEAP
        };
        let wrapped = wrap_key_with_passphrase(b"pw", &pepper, &key, b"lib", cost).unwrap();
        let mut cheaper = wrapped.clone();
        cheaper[1..5].copy_from_slice(&64u32.to_be_bytes());
        assert!(unwrap_key_with_passphrase(b"pw", &pepper, &cheaper, b"lib").is_err());
        let mut huge = wrapped;
        huge[1..5].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(matches!(
            unwrap_key_with_passphrase(b"pw", &pepper, &huge, b"lib"),
            Err(CryptoError::Unwrap)
        ));
    }

    #[test]
    fn the_default_cost_round_trips() {
        let pepper = SecretKey::generate().unwrap();
        let key = SecretKey::generate().unwrap();
        let wrapped =
            wrap_key_with_passphrase(b"pw", &pepper, &key, b"lib", PassphraseCost::DEFAULT)
                .unwrap();
        assert_eq!(
            unwrap_key_with_passphrase(b"pw", &pepper, &wrapped, b"lib").unwrap(),
            key
        );
    }
}
