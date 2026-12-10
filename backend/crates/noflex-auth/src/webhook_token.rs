// SPDX-License-Identifier: AGPL-3.0-only

//! Tokens in users' per-user plugin webhook URLs. A token is a selector,
//! which finds its row, and a secret; only the whole token's SHA-256 is kept,
//! and a presented token's is compared with it in constant time, so neither
//! the lookup nor the comparison says how much of a guess was right.

use noflex_storage::{Storage, StorageResult, domain::PluginWebhook};
use subtle::ConstantTimeEq as _;

use crate::{AuthError, hash_api_key, rand_bytes};

/// Prefix marking a credential as a webhook URL's token.
pub const WEBHOOK_TOKEN_PREFIX: &str = "nfh_";

/// Hex digits of the selector, after the prefix.
const SELECTOR_LEN: usize = 32;
/// Hex digits of the secret, after the selector.
const SECRET_LEN: usize = 64;

/// A freshly minted webhook token: `token` goes to its user exactly once,
/// `selector` and `hash` to storage.
pub struct WebhookToken {
    pub token: String,
    pub selector: String,
    pub hash: String,
}

impl std::fmt::Debug for WebhookToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookToken")
            .field("selector", &self.selector)
            .finish_non_exhaustive()
    }
}

/// Mint a webhook token: `nfh_`, a 128-bit selector and a 256-bit secret,
/// hex-encoded.
///
/// # Errors
///
/// The OS refusing randomness.
pub fn generate_webhook_token() -> Result<WebhookToken, AuthError> {
    let selector = hex::encode(&rand_bytes()?[..SELECTOR_LEN / 2]);
    let token = format!(
        "{WEBHOOK_TOKEN_PREFIX}{selector}{}",
        hex::encode(rand_bytes()?)
    );
    Ok(WebhookToken {
        hash: hash_api_key(&token),
        token,
        selector,
    })
}

/// The selector of a well-formed token.
fn selector(token: &str) -> Option<&str> {
    let rest = token.strip_prefix(WEBHOOK_TOKEN_PREFIX)?;
    (rest.len() == SELECTOR_LEN + SECRET_LEN
        && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    .then(|| &rest[..SELECTOR_LEN])
}

/// The webhook `token` opens, if it's one storage holds.
///
/// # Errors
///
/// Storage failing to look it up.
pub async fn webhook_for_token(
    storage: &dyn Storage,
    token: &str,
) -> StorageResult<Option<PluginWebhook>> {
    let Some(selector) = selector(token) else {
        return Ok(None);
    };
    let Some(webhook) = storage.plugin_webhook(selector).await? else {
        return Ok(None);
    };
    let presented = hash_api_key(token);
    Ok(bool::from(presented.as_bytes().ct_eq(webhook.token_hash.as_bytes())).then_some(webhook))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use noflex_core::{UserId, UserRole};
    use noflex_storage::domain::User;
    use noflex_storage_turso::TursoStore;
    use time::OffsetDateTime;

    use super::*;

    #[tokio::test]
    async fn only_the_whole_token_opens_its_webhook() {
        let store = Arc::new(TursoStore::open_temp().await.unwrap());
        store.migrate().await.unwrap();
        let user = User {
            id: UserId::new(),
            username: "hooked".into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: false,
            role: UserRole::User,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        };
        store.upsert_user(&user).await.unwrap();
        let minted = generate_webhook_token().unwrap();
        assert_eq!(selector(&minted.token), Some(minted.selector.as_str()));
        let webhook = PluginWebhook {
            plugin_id: "plugin".into(),
            route_key: "plays".into(),
            user_id: user.id,
            selector: minted.selector.clone(),
            token_hash: minted.hash.clone(),
            created_at: OffsetDateTime::now_utc(),
        };
        store.put_plugin_webhook(&webhook).await.unwrap();
        let found = webhook_for_token(store.as_ref(), &minted.token)
            .await
            .unwrap()
            .expect("the token opens its webhook");
        assert_eq!(found.user_id, user.id);

        let last = minted.token.chars().last().unwrap();
        let wrong = format!(
            "{}{}",
            &minted.token[..minted.token.len() - 1],
            if last == '0' { '1' } else { '0' }
        );
        for token in [
            wrong.as_str(),
            &minted.token[..minted.token.len() - 1],
            &minted.token.to_uppercase(),
            &minted.token[WEBHOOK_TOKEN_PREFIX.len()..],
        ] {
            assert!(
                webhook_for_token(store.as_ref(), token)
                    .await
                    .unwrap()
                    .is_none(),
                "{token}"
            );
        }
        assert!(!format!("{minted:?}").contains(&minted.token));
    }
}
