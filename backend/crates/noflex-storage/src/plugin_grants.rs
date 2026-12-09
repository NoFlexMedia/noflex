// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{LibraryId, UserId};

use crate::domain::DurableTopic;

/// One kind of grant an administrator gave one plugin, whole. Setting one
/// ([`Storage::set_plugin_grant`](crate::Storage::set_plugin_grant)) replaces
/// what the plugin had of that kind, or for [`Self::UserEvents`] and
/// [`Self::ProviderRoute`] of that topic or contract; an empty one revokes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginGrant {
    /// Direct events on `topic` about these users.
    UserEvents { topic: String, users: EventAudience },
    /// Owners whose managed Photos previews the plugin may read for them.
    PhotoPreviews { owners: Vec<UserId> },
    /// Libraries whose files `host-media` may read.
    MediaRead { libraries: Vec<LibraryId> },
    /// Libraries the plugin's `[[analysis]]` claims may analyse.
    Analysis { libraries: Vec<LibraryId> },
    /// The providers the plugin's calls on `contract` may reach, preferred
    /// first.
    ProviderRoute {
        contract: String,
        providers: Vec<String>,
    },
    /// The `public = true` route keys served without signing in.
    PublicRoutes { routes: Vec<String> },
    /// Topics delivered from the durable outbox rather than the live bus.
    DurableEvents { topics: Vec<DurableTopic> },
    /// The `[api_mount]` prefixes served at the server's root, each only
    /// while its manifest still declares it.
    ApiMounts { prefixes: Vec<String> },
}

/// Whose direct events a [`PluginGrant::UserEvents`] covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventAudience {
    /// Every user, those created later included.
    Everyone,
    /// Exactly these users; none revokes the grant.
    Users(Vec<UserId>),
}

impl EventAudience {
    /// Whether `user`'s events are covered.
    pub fn includes(&self, user: UserId) -> bool {
        match self {
            Self::Everyone => true,
            Self::Users(users) => users.contains(&user),
        }
    }
}

impl PluginGrant {
    /// Whether the grant allows nothing, so setting it revokes its kind.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::UserEvents { users, .. } => {
                matches!(users, EventAudience::Users(users) if users.is_empty())
            }
            Self::PhotoPreviews { owners } => owners.is_empty(),
            Self::MediaRead { libraries } | Self::Analysis { libraries } => libraries.is_empty(),
            Self::ProviderRoute { providers, .. } => providers.is_empty(),
            Self::PublicRoutes { routes } => routes.is_empty(),
            Self::DurableEvents { topics } => topics.is_empty(),
            Self::ApiMounts { prefixes } => prefixes.is_empty(),
        }
    }
}
