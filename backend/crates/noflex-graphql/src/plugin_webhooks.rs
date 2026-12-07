// SPDX-License-Identifier: AGPL-3.0-only
//
// Each signed-in user's own secret URLs for plugins' per-user webhook routes:
// what an external service (a media player's play events, a scrobble push)
// calls to act for them without signing in. A URL is shown once, when it's
// made; only its token's hash is kept, so making another replaces it.

use std::sync::Arc;

use async_graphql::{Context, ErrorExtensions as _, ID, Object, SimpleObject};
use noflex_core::UserId;
use noflex_plugin_host::{PluginRegistry, http_routes::WebhookRoute};
use noflex_storage::{Storage, domain::PluginWebhook as StoredWebhook};
use time::OffsetDateTime;

use crate::{error::gql_err, users::authed_principal};

/// The base URL external services reach the server at, `public_url` in its
/// configuration, without a trailing slash.
#[derive(Debug, Clone)]
pub struct PublicUrl(pub String);

/// The code of an error naming a route the caller can't make a URL for: no
/// such per-user route of a loaded plugin, or one not granted now.
pub const UNKNOWN_PLUGIN_WEBHOOK: &str = "UNKNOWN_PLUGIN_WEBHOOK";

/// A plugin's per-user webhook route, and whether the caller has a URL for it.
#[derive(SimpleObject, Debug, Clone)]
pub struct PluginWebhook {
    /// `<plugin id>/<route key>`.
    pub id: ID,
    pub plugin_id: String,
    pub plugin_name: String,
    pub route_key: String,
    /// What the plugin says the route is for.
    pub label: Option<String>,
    pub method: String,
    /// The path after the URL's token. A `{name}` part is the caller's to
    /// fill in, as the service sending to it needs.
    pub path: String,
    /// When the caller's URL was made; null while they have none.
    pub created_at: Option<OffsetDateTime>,
}

impl PluginWebhook {
    fn of(route: &WebhookRoute, stored: Option<&StoredWebhook>) -> Self {
        Self {
            id: ID(format!("{}/{}", route.plugin_id, route.key)),
            plugin_id: route.plugin_id.clone(),
            plugin_name: route.plugin_name.clone(),
            route_key: route.key.clone(),
            label: route.label.clone(),
            method: route.method.clone(),
            path: route.path.clone(),
            created_at: stored.map(|webhook| webhook.created_at),
        }
    }
}

/// A URL just made, shown this once.
#[derive(SimpleObject, Debug, Clone)]
pub struct PluginWebhookUrl {
    pub webhook: PluginWebhook,
    /// Absolute when the server has a `public_url`; otherwise a path to
    /// resolve against the address the service reaches the server at.
    /// Whoever holds it acts as the caller on this route, so it's a secret.
    pub url: String,
}

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

fn registry<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<PluginRegistry>> {
    ctx.data::<Arc<PluginRegistry>>()
        .map_err(|_| async_graphql::Error::new("plugin registry not configured"))
}

/// The per-user route `route_key` of `plugin_id`, if it's available now.
fn route(
    ctx: &Context<'_>,
    plugin_id: &str,
    route_key: &str,
) -> async_graphql::Result<WebhookRoute> {
    registry(ctx)?
        .webhook_routes()
        .into_iter()
        .find(|route| route.plugin_id == plugin_id && route.key == route_key)
        .ok_or_else(|| {
            async_graphql::Error::new("no such webhook")
                .extend_with(|_, ext| ext.set("code", UNKNOWN_PLUGIN_WEBHOOK))
        })
}

async fn stored(ctx: &Context<'_>, user: UserId) -> async_graphql::Result<Vec<StoredWebhook>> {
    storage(ctx)?
        .user_plugin_webhooks(user)
        .await
        .map_err(gql_err)
}

#[derive(Default)]
pub struct PluginWebhooksQuery;

#[Object]
impl PluginWebhooksQuery {
    /// The per-user webhook routes the caller can make a URL for: those of
    /// loaded plugins an administrator granted, by plugin then manifest order.
    async fn my_plugin_webhooks(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<PluginWebhook>> {
        let principal = authed_principal(ctx)?;
        let stored = stored(ctx, principal.user_id).await?;
        Ok(registry(ctx)?
            .webhook_routes()
            .iter()
            .map(|route| {
                let mine = stored
                    .iter()
                    .find(|w| w.plugin_id == route.plugin_id && w.route_key == route.key);
                PluginWebhook::of(route, mine)
            })
            .collect())
    }
}

#[derive(Default)]
pub struct PluginWebhooksMutation;

#[Object]
impl PluginWebhooksMutation {
    /// Make the caller a URL for a per-user webhook route, replacing any they
    /// had, which stops working at once. The URL is answered this once.
    async fn create_plugin_webhook_url(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        route_key: String,
    ) -> async_graphql::Result<PluginWebhookUrl> {
        let principal = authed_principal(ctx)?;
        let route = route(ctx, &plugin_id, &route_key)?;
        let minted = noflex_auth::generate_webhook_token().map_err(gql_err)?;
        let webhook = StoredWebhook {
            plugin_id: route.plugin_id.clone(),
            route_key: route.key.clone(),
            user_id: principal.user_id,
            selector: minted.selector.clone(),
            token_hash: minted.hash.clone(),
            created_at: OffsetDateTime::now_utc(),
        };
        storage(ctx)?
            .put_plugin_webhook(&webhook)
            .await
            .map_err(gql_err)?;
        tracing::info!(
            target: noflex_plugin_host::audit::TARGET,
            event = "plugin_webhook_created",
            plugin = %route.plugin_id,
            route = %route.key,
            user = %principal.user_id,
        );
        let base = ctx.data_opt::<PublicUrl>().map_or("", |url| url.0.as_str());
        Ok(PluginWebhookUrl {
            url: format!(
                "{base}/api/plugins/{}/{}/{}/{}",
                route.plugin_id,
                noflex_plugin_host::http_routes::WEBHOOK_SEGMENT,
                minted.token,
                route.path
            ),
            webhook: PluginWebhook::of(&route, Some(&webhook)),
        })
    }

    /// Stop the caller's URL for a per-user webhook route. Answers the route
    /// as it is now, without a URL, or null when they had none.
    async fn revoke_plugin_webhook_url(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        route_key: String,
    ) -> async_graphql::Result<Option<PluginWebhook>> {
        let principal = authed_principal(ctx)?;
        let Some(removed) = storage(ctx)?
            .delete_plugin_webhook(principal.user_id, &plugin_id, &route_key)
            .await
            .map_err(gql_err)?
        else {
            return Ok(None);
        };
        tracing::info!(
            target: noflex_plugin_host::audit::TARGET,
            event = "plugin_webhook_revoked",
            plugin = %plugin_id,
            route = %route_key,
            user = %principal.user_id,
        );
        // A route no longer offered still answers, so a client can drop it.
        let route = route(ctx, &plugin_id, &route_key).unwrap_or(WebhookRoute {
            plugin_id: removed.plugin_id,
            plugin_name: plugin_id,
            key: removed.route_key,
            label: None,
            method: String::new(),
            path: String::new(),
        });
        Ok(Some(PluginWebhook::of(&route, None)))
    }
}
