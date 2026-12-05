// SPDX-License-Identifier: AGPL-3.0-only

//! Bearer tokens for things a link opens, derived from the thing's id under
//! the server's signing key: the server keeps nothing that opens the link,
//! yet its owner can be shown it again, and deleting the thing revokes it.

use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;
use uuid::Uuid;

use crate::JwtConfig;

/// Bytes of the tag a token carries: 128 bits, beyond guessing.
const TAG_LEN: usize = 16;

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    for part in parts {
        inner.update(part);
    }
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn tag(cfg: &JwtConfig, purpose: &str, id: &Uuid) -> [u8; 32] {
    hmac_sha256(&cfg.secret, &[purpose.as_bytes(), &[0], id.as_bytes()])
}

/// The token that opens `id` for `purpose` (which keeps one kind of link's
/// tokens from opening another's): 64 lowercase hex digits.
pub fn sign_link_token(cfg: &JwtConfig, purpose: &str, id: Uuid) -> String {
    let mut bytes = [0u8; 16 + TAG_LEN];
    bytes[..16].copy_from_slice(id.as_bytes());
    bytes[16..].copy_from_slice(&tag(cfg, purpose, &id)[..TAG_LEN]);
    hex::encode(bytes)
}

/// The id `token` opens for `purpose`, if this server signed it.
pub fn verify_link_token(cfg: &JwtConfig, purpose: &str, token: &str) -> Option<Uuid> {
    let bytes = hex::decode(token).ok()?;
    if bytes.len() != 16 + TAG_LEN {
        return None;
    }
    let id = Uuid::from_slice(&bytes[..16]).ok()?;
    let expected = tag(cfg, purpose, &id);
    bool::from(bytes[16..].ct_eq(&expected[..TAG_LEN])).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        let mac = hmac_sha256(b"Jefe", &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(
            hex::encode(mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn a_token_opens_its_own_id_and_purpose_only() {
        let cfg = JwtConfig::dev(b"a test signing key, long enough!!").expect("key");
        let id = Uuid::now_v7();
        let token = sign_link_token(&cfg, "share", id);
        assert_eq!(token.len(), 64);
        assert_eq!(verify_link_token(&cfg, "share", &token), Some(id));
        assert_eq!(verify_link_token(&cfg, "other", &token), None);
        let mut forged = token.clone().into_bytes();
        forged[63] = if forged[63] == b'0' { b'1' } else { b'0' };
        assert_eq!(
            verify_link_token(&cfg, "share", &String::from_utf8(forged).unwrap()),
            None
        );
        let other = JwtConfig::dev(b"another server's key, also long!").expect("key");
        assert_eq!(verify_link_token(&other, "share", &token), None);
        assert_eq!(verify_link_token(&cfg, "share", "not hex"), None);
    }
}
