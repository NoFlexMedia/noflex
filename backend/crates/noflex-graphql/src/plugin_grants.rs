// SPDX-License-Identifier: AGPL-3.0-only
//
// Administrators granting plugins what their manifests declare they may be
// granted. `Plugin.access` says what that is and what each has; each
// mutation replaces one kind (or one topic or contract) whole, and an empty
// list revokes it. Grants apply at once, without a reload.

use std::sync::Arc;

use async_graphql::{Context, Object};
use noflex_core::{LibraryId, UserId};
use noflex_plugin_host::{EventAudience, Plugin, PluginGrant, PluginId, PluginRegistry};
use noflex_storage::domain::DurableTopic;

use crate::{access, error::gql_err};

/// A grant a plugin can't be given: something its manifest doesn't declare,
/// a provider route that would make a dependency cycle, a Photos library, or
/// a user or library that doesn't exist.
pub const INVALID_PLUGIN_GRANT: &str = "INVALID_PLUGIN_GRANT";

#[derive(Default)]
pub struct PluginGrantsMutation;

/// Apply `grant` to `plugin_id` for `ctx`'s administrator, and answer with
/// the plugin as it is now, or null when it isn't loaded.
async fn set(
    ctx: &Context<'_>,
    plugin_id: String,
    grant: PluginGrant,
) -> async_graphql::Result<Option<Plugin>> {
    let admin = access::require_admin(ctx)?;
    let registry = ctx
        .data::<Arc<PluginRegistry>>()
        .map_err(|_| async_graphql::Error::new("plugin registry not configured"))?;
    let id = PluginId(plugin_id);
    let revokes = grant.is_empty();
    registry
        .set_grant(&id, grant.clone())
        .await
        .map_err(gql_err)?;
    tracing::info!(
        target: noflex_plugin_host::audit::TARGET,
        event = "plugin_grant",
        plugin = %id,
        admin = %admin.user_id,
        revokes,
        grant = ?grant,
    );
    Ok(registry.get(&id))
}

#[Object]
impl PluginGrantsMutation {
    /// Which users' direct events on `topic` the plugin receives: every
    /// user's with `everyone`, else exactly `users`'; neither revokes it.
    /// Admin only.
    async fn set_plugin_event_users(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        topic: String,
        everyone: bool,
        users: Vec<UserId>,
    ) -> async_graphql::Result<Option<Plugin>> {
        let users = if everyone {
            EventAudience::Everyone
        } else {
            EventAudience::Users(users)
        };
        set(ctx, plugin_id, PluginGrant::UserEvents { topic, users }).await
    }

    /// The libraries whose files the plugin may read through `host-media`,
    /// for users who can see them. Admin only.
    async fn set_plugin_media_libraries(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        libraries: Vec<LibraryId>,
    ) -> async_graphql::Result<Option<Plugin>> {
        set(ctx, plugin_id, PluginGrant::MediaRead { libraries }).await
    }

    /// The libraries the plugin's analysis claims may analyse. Admin only.
    async fn set_plugin_analysis_libraries(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        libraries: Vec<LibraryId>,
    ) -> async_graphql::Result<Option<Plugin>> {
        set(ctx, plugin_id, PluginGrant::Analysis { libraries }).await
    }

    /// The owners whose Photos previews the plugin may read, acting for
    /// them. Admin only.
    async fn set_plugin_photo_preview_owners(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        owners: Vec<UserId>,
    ) -> async_graphql::Result<Option<Plugin>> {
        set(ctx, plugin_id, PluginGrant::PhotoPreviews { owners }).await
    }

    /// The providers the plugin's calls on `contract` may reach, preferred
    /// first. Admin only.
    async fn set_plugin_provider_route(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        contract: String,
        providers: Vec<String>,
    ) -> async_graphql::Result<Option<Plugin>> {
        set(
            ctx,
            plugin_id,
            PluginGrant::ProviderRoute {
                contract,
                providers,
            },
        )
        .await
    }

    /// The `public = true` routes served without signing in, by key. Admin
    /// only.
    async fn set_plugin_public_routes(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        routes: Vec<String>,
    ) -> async_graphql::Result<Option<Plugin>> {
        set(ctx, plugin_id, PluginGrant::PublicRoutes { routes }).await
    }

    /// Serve the plugin's `[api_mount]` at the server's root, or stop
    /// serving it. Apps outside NoFlex reach it with an API key. Admin only.
    async fn set_plugin_api_mount(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        granted: bool,
    ) -> async_graphql::Result<Option<Plugin>> {
        access::require_admin(ctx)?;
        let prefixes = if granted {
            let registry = ctx
                .data::<Arc<PluginRegistry>>()
                .map_err(|_| async_graphql::Error::new("plugins not configured"))?;
            let plugin = registry
                .get_plugin(&PluginId(plugin_id.clone()))
                .ok_or_else(|| gql_err(noflex_plugin_host::GrantError::NotLoaded))?;
            let mount = plugin.manifest.api_mount.as_ref().ok_or_else(|| {
                gql_err(noflex_plugin_host::GrantError::Invalid(
                    "the plugin doesn't mount an API".into(),
                ))
            })?;
            vec![mount.prefix.clone()]
        } else {
            Vec::new()
        };
        set(ctx, plugin_id, PluginGrant::ApiMounts { prefixes }).await
    }

    /// The topics delivered to the plugin from the durable outbox, retried
    /// and replayed after downtime, rather than live. Admin only.
    async fn set_plugin_durable_events(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        topics: Vec<String>,
    ) -> async_graphql::Result<Option<Plugin>> {
        let topics = topics
            .iter()
            .map(|name| {
                DurableTopic::ALL
                    .into_iter()
                    .find(|topic| topic.as_str() == name)
                    .ok_or_else(|| {
                        gql_err(noflex_plugin_host::GrantError::Invalid(format!(
                            "`{name}` can't be delivered durably"
                        )))
                    })
            })
            .collect::<Result<_, _>>()?;
        set(ctx, plugin_id, PluginGrant::DurableEvents { topics }).await
    }
}
