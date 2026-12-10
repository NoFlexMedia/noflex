// SPDX-License-Identifier: AGPL-3.0-only

//! An API for apps outside NoFlex, mounted at the server's `/{prefix}/` by
//! a plugin's `[api_mount]` once an administrator grants it. The server's
//! edge checks the API key a request carries and asks the mount to answer,
//! bound to the key's user or, when it can't bind one, to no one with why,
//! so the plugin refuses in its protocol's own terms. An answer is a body,
//! or a track or artwork the server sends itself.

use std::{
    sync::{Arc, Weak},
    time::Instant,
};

use noflex_core::{UserId, WorkId};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
pub use wit::{AudioFormat, BodyFormat};

use crate::{
    HookKind, HostError, LoadedPlugin, PluginId, PluginRegistry, activation::Activation,
    bindings::api_mount::exports::noflex::plugin::api_mount as wit,
};

/// Requests one mount answers at once; more wait their turn.
pub(crate) const CONCURRENT_REQUESTS: usize = 16;
/// The largest body a mount may answer.
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
/// The largest body answering a request bound to no one: a protocol's
/// refusal. The plugin's memory is shared with the calls it serves for its
/// users, so what it says to no one is kept to what a refusal needs.
pub const MAX_UNBOUND_BODY_BYTES: usize = 16 * 1024;
const MAX_FIELD_BYTES: usize = 64;
const MAX_REFUSED: usize = 16;
const MAX_PREFIX_BYTES: usize = 32;

/// Paths the server serves itself, and the web app's top-level pages, which
/// no mount may take.
const RESERVED_PREFIXES: &[&str] = &[
    "account",
    "admin",
    "api",
    "app",
    "artwork-candidates",
    "assets",
    "attributions",
    "auth",
    "avatars",
    "book-series",
    "browse",
    "collections",
    "discover",
    "download",
    "graphql",
    "health",
    "healthz",
    "images",
    "invite",
    "libraries",
    "metrics",
    "music",
    "optimized",
    "people",
    "photos",
    "plugins",
    "read",
    "s",
    "search",
    "static",
    "stream",
    "title-art",
    "trickplay",
    "watch-rooms",
    "watchlist",
    "welcome",
    "works",
];

/// Which API keys open a mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyScope {
    /// Music-scoped keys and full ones.
    Music,
}

/// A manifest's `[api_mount]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiMountSpec {
    /// The first path segment: lowercase letters, digits and inner `-`.
    pub prefix: String,
    /// The query or form field carrying the API key.
    pub credential: String,
    /// Fields carrying a way of signing in the mount refuses (a username, a
    /// password, a token made from one). They never reach the plugin: alone
    /// they bind no one as `unsupported`, beside the key as `conflicting`.
    #[serde(default)]
    pub refused: Vec<String>,
    pub key_scope: KeyScope,
}

impl ApiMountSpec {
    /// Refuse a prefix the server serves itself, or fields no request could
    /// carry.
    pub(crate) fn check(&self) -> Result<(), String> {
        let prefix = self.prefix.as_str();
        let shaped = !prefix.is_empty()
            && prefix.len() <= MAX_PREFIX_BYTES
            && prefix.starts_with(|c: char| c.is_ascii_lowercase())
            && !prefix.ends_with('-')
            && prefix
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !shaped {
            return Err(format!(
                "[api_mount] prefix `{prefix}` must be lowercase letters, digits and inner `-`"
            ));
        }
        if RESERVED_PREFIXES.contains(&prefix) {
            return Err(format!("[api_mount] prefix `{prefix}` is the server's own"));
        }
        let field = |name: &str| {
            !name.is_empty()
                && name.len() <= MAX_FIELD_BYTES
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        };
        if !field(&self.credential) {
            return Err(format!(
                "[api_mount] credential `{}` isn't a field name",
                self.credential
            ));
        }
        if self.refused.len() > MAX_REFUSED {
            return Err(format!("[api_mount] refuses at most {MAX_REFUSED} fields"));
        }
        for (index, name) in self.refused.iter().enumerate() {
            if !field(name) || *name == self.credential || self.refused[..index].contains(name) {
                return Err(format!("[api_mount] refused field `{name}` is invalid"));
            }
        }
        Ok(())
    }
}

/// Why a request is bound to no one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthFailure {
    /// No credential at all.
    Missing,
    /// Only fields the mount refuses.
    Unsupported,
    /// The key beside a refused field, or more than one key.
    Conflicting,
    /// An unknown or revoked key, one whose scope doesn't open the mount,
    /// or any key while its client is locked out.
    Invalid,
}

/// The user a request acts for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiCaller {
    pub user: UserId,
    pub username: String,
    pub admin: bool,
}

/// One request, as the server's edge hands it on.
#[derive(Debug, Clone)]
pub struct ApiRequest {
    pub method: String,
    /// Under the prefix, decoded, without a leading slash.
    pub path: String,
    /// The query's pairs then a form body's, without the credential and
    /// refused fields.
    pub params: Vec<(String, String)>,
    pub auth: Result<ApiCaller, AuthFailure>,
}

/// A mount's answer, checked.
#[derive(Debug, Clone, PartialEq)]
pub enum ApiAnswer {
    Body {
        status: u16,
        format: BodyFormat,
        content: Vec<u8>,
    },
    /// A track the server sends, to a caller who can see it.
    Media {
        track: WorkId,
        format: AudioFormat,
        max_bitrate_kbps: Option<u32>,
        /// Where an encode starts, in ms into the track.
        start_ms: u64,
        download: bool,
    },
    /// Artwork the server sends, to a caller who can see the work.
    Artwork { work: WorkId, size: Option<u32> },
}

/// Why a mount gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ApiMountError {
    /// Unloaded, or its grant revoked, since the request arrived.
    #[error("not found")]
    NotFound,
    #[error("busy")]
    Busy,
    #[error("timed out")]
    TimedOut,
    /// Trapped, or answered something the host doesn't send.
    #[error("bad answer")]
    BadGuest,
}

/// A granted mount of a loaded plugin.
#[derive(Clone)]
pub struct ApiMount {
    id: PluginId,
    plugin: Weak<LoadedPlugin>,
    live: Activation,
    spec: ApiMountSpec,
    slots: Arc<Semaphore>,
    grants: Arc<crate::PluginGrants>,
}

impl PluginRegistry {
    /// The mount at `prefix`, if a loaded plugin declares one there and
    /// holds its grant now. Two plugins granted the same prefix: the first by
    /// id answers.
    pub fn api_mount(&self, prefix: &str) -> Option<ApiMount> {
        let grants = self.grants.current();
        let mut mounts: Vec<Arc<LoadedPlugin>> = self
            .loaded()
            .into_iter()
            .filter(|plugin| {
                plugin.exports(HookKind::ApiMount)
                    && plugin
                        .manifest
                        .api_mount
                        .as_ref()
                        .is_some_and(|mount| mount.prefix == prefix)
                    && grants.api_mount_allowed(&plugin.id.0, prefix)
            })
            .collect();
        mounts.sort_by(|a, b| a.id.0.cmp(&b.id.0));
        let plugin = mounts.into_iter().next()?;
        Some(ApiMount {
            id: plugin.id.clone(),
            plugin: Arc::downgrade(&plugin),
            live: plugin.activation(),
            spec: plugin.manifest.api_mount.clone()?,
            slots: plugin.api_slots.clone(),
            grants: Arc::clone(&self.grants),
        })
    }
}

impl ApiMount {
    pub fn spec(&self) -> &ApiMountSpec {
        &self.spec
    }

    pub fn plugin_id(&self) -> &str {
        &self.id.0
    }

    /// Ask the plugin to answer `request` by `deadline`, waiting for a turn
    /// among the mount's requests under way.
    pub async fn call(
        &self,
        request: ApiRequest,
        deadline: Instant,
    ) -> Result<ApiAnswer, ApiMountError> {
        let deadline = tokio::time::Instant::from_std(deadline);
        let _slot = tokio::time::timeout_at(deadline, self.slots.clone().acquire_owned())
            .await
            .map_err(|_| ApiMountError::Busy)?
            .map_err(|_| ApiMountError::NotFound)?;
        // A revocation or an unload while the request waited stops it.
        if !self.live.is_live()
            || !self
                .grants
                .current()
                .api_mount_allowed(&self.id.0, &self.spec.prefix)
        {
            return Err(ApiMountError::NotFound);
        }
        let plugin = self.plugin.upgrade().ok_or(ApiMountError::NotFound)?;
        let user = request.auth.as_ref().ok().map(|caller| caller.user);
        let wit_request = wit::Request {
            method: request.method,
            path: request.path,
            params: request.params,
            auth: match request.auth {
                Ok(caller) => Ok(wit::Caller {
                    user_id: caller.user.to_string(),
                    username: caller.username,
                    admin: caller.admin,
                }),
                Err(failure) => Err(match failure {
                    AuthFailure::Missing => wit::AuthFailure::Missing,
                    AuthFailure::Unsupported => wit::AuthFailure::Unsupported,
                    AuthFailure::Conflicting => wit::AuthFailure::Conflicting,
                    AuthFailure::Invalid => wit::AuthFailure::Invalid,
                }),
            },
        };
        let mut retired = self.live.subscribe();
        let answer = tokio::select! {
            biased;
            _ = retired.wait_for(|live| !*live) => Err(ApiMountError::NotFound),
            _ = tokio::time::sleep_until(deadline) => Err(ApiMountError::TimedOut),
            answer = plugin.call_api_mount(wit_request, user) => answer.map_err(|error| match error {
                HostError::Overloaded { .. } => ApiMountError::Busy,
                HostError::DeadlineExceeded { .. } => ApiMountError::TimedOut,
                _ => ApiMountError::BadGuest,
            }),
        };
        let answer = answer.and_then(|answer| checked(answer, user.is_some()));
        tracing::info!(
            target: crate::audit::TARGET,
            event = "api_mount",
            plugin = %self.id,
            user = user.map(tracing::field::display),
            answer = match &answer {
                Ok(ApiAnswer::Body { .. }) => "body",
                Ok(ApiAnswer::Media { .. }) => "media",
                Ok(ApiAnswer::Artwork { .. }) => "artwork",
                Err(_) => "none",
            },
            error = answer.as_ref().err().map(tracing::field::display),
        );
        answer
    }
}

/// What the host sends of `answer`: a body within its bounds, or a track or
/// artwork named by a well-formed id, and to no one only a short body.
fn checked(answer: wit::Response, bound: bool) -> Result<ApiAnswer, ApiMountError> {
    let work = |id: &str| {
        id.parse::<uuid::Uuid>()
            .map(WorkId::from_uuid)
            .map_err(|_| ApiMountError::BadGuest)
    };
    let answer = match answer {
        wit::Response::Body(body) => {
            let limit = if bound {
                MAX_BODY_BYTES
            } else {
                MAX_UNBOUND_BODY_BYTES
            };
            if !matches!(body.status, 200 | 400..=404 | 500..=503) || body.content.len() > limit {
                return Err(ApiMountError::BadGuest);
            }
            ApiAnswer::Body {
                status: body.status,
                format: body.format,
                content: body.content,
            }
        }
        wit::Response::Media(media) => ApiAnswer::Media {
            track: work(&media.track)?,
            format: media.format,
            max_bitrate_kbps: media.max_bitrate_kbps,
            start_ms: media.start_ms,
            download: media.download,
        },
        wit::Response::Artwork(artwork) => ApiAnswer::Artwork {
            work: work(&artwork.work)?,
            size: artwork.size,
        },
    };
    if !bound && !matches!(answer, ApiAnswer::Body { .. }) {
        return Err(ApiMountError::BadGuest);
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(prefix: &str) -> ApiMountSpec {
        ApiMountSpec {
            prefix: prefix.into(),
            credential: "apiKey".into(),
            refused: vec!["u".into(), "p".into()],
            key_scope: KeyScope::Music,
        }
    }

    #[test]
    fn a_mount_never_takes_a_path_the_server_serves() {
        assert!(spec("rest").check().is_ok());
        for prefix in ["api", "graphql", "stream", "images", "music", "photos", "s"] {
            assert!(spec(prefix).check().is_err(), "{prefix}");
        }
        for prefix in ["", "Rest", "re/st", "_app", "rest-", "1rest", "a.b"] {
            assert!(spec(prefix).check().is_err(), "{prefix:?}");
        }
        let mut refusing_its_key = spec("rest");
        refusing_its_key.refused.push("apiKey".into());
        assert!(refusing_its_key.check().is_err());
    }

    #[test]
    fn no_one_is_answered_with_more_than_a_short_refusal() {
        let body = |len| {
            wit::Response::Body(wit::Body {
                status: 200,
                format: BodyFormat::Xml,
                content: vec![b'x'; len],
            })
        };
        assert!(checked(body(MAX_UNBOUND_BODY_BYTES), false).is_ok());
        assert_eq!(
            checked(body(MAX_UNBOUND_BODY_BYTES + 1), false),
            Err(ApiMountError::BadGuest)
        );
        assert!(checked(body(MAX_UNBOUND_BODY_BYTES + 1), true).is_ok());
        let track = || {
            wit::Response::Media(wit::Media {
                track: WorkId::new().to_string(),
                format: AudioFormat::Original,
                max_bitrate_kbps: None,
                start_ms: 0,
                download: false,
            })
        };
        assert_eq!(checked(track(), false), Err(ApiMountError::BadGuest));
        assert!(checked(track(), true).is_ok());
        let redirect = wit::Response::Body(wit::Body {
            status: 302,
            format: BodyFormat::Text,
            content: Vec::new(),
        });
        assert_eq!(checked(redirect, true), Err(ApiMountError::BadGuest));
    }
}
