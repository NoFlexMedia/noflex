// SPDX-License-Identifier: AGPL-3.0-only
//
// Administrators editing the settings a plugin's manifest declares. The
// values go to storage, over config.toml, and the plugin reloads with them.

use std::sync::Arc;

use async_graphql::{Context, ErrorExtensions as _, InputObject, Object};
use noflex_plugin_host::{Plugin, PluginId, PluginRegistry};
use noflex_storage::{PluginKvUsage, Storage, domain::PluginDataRemoval};

use crate::{access, error::gql_err};

/// A plugin setting a mutation can't take: an unknown key, a value that
/// doesn't fit its kind, or clearing a required one nothing else sets.
pub const INVALID_PLUGIN_SETTING: &str = "INVALID_PLUGIN_SETTING";

/// One value for `setPluginSettings`.
#[derive(InputObject, Debug)]
pub struct PluginSettingInput {
    pub key: String,
    /// In the form `PluginSetting.value` takes (`true`, `42`). Null or empty
    /// clears the key, so config.toml or the default applies again.
    pub value: Option<String>,
}

/// A new or changed connection for `savePluginConnection`.
#[derive(InputObject, Debug)]
pub struct PluginConnectionInput {
    /// The connection to change; null adds one.
    pub id: Option<String>,
    pub name: String,
    /// Fields to set or clear, as for `setPluginSettings`. Fields left out
    /// keep their value.
    pub values: Vec<PluginSettingInput>,
}

fn settings_error(plugin_id: &str, e: noflex_plugin_host::SettingsError) -> async_graphql::Error {
    if e.is_bad_input() {
        gql_err(e).extend_with(|_, ext| ext.set("code", INVALID_PLUGIN_SETTING))
    } else {
        tracing::warn!(plugin = %plugin_id, error = %e, "saving plugin settings failed");
        async_graphql::Error::new("saving plugin settings failed")
    }
}

fn registry<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<PluginRegistry>> {
    ctx.data::<Arc<PluginRegistry>>()
        .map_err(|_| async_graphql::Error::new("plugin registry not configured"))
}

#[derive(Default)]
pub struct PluginSettingsQuery;

#[Object]
impl PluginSettingsQuery {
    /// Snapshot of live key-value storage for a plugin, including its user
    /// scopes. Available after uninstall. Admin only.
    async fn plugin_storage_usage(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
    ) -> async_graphql::Result<PluginKvUsage> {
        access::require_admin(ctx)?;
        ctx.data::<Arc<dyn Storage>>()?
            .plugin_kv_usage(&plugin_id)
            .await
            .map_err(gql_err)
    }
}

#[derive(Default)]
pub struct PluginSettingsMutation;

#[Object]
impl PluginSettingsMutation {
    /// Set or clear several of a loaded plugin's settings at once and reload
    /// it with them. Every value is checked against the plugin's manifest
    /// first, and any that fails (`INVALID_PLUGIN_SETTING`) leaves all of
    /// them unchanged. Secret writes go in the audit log by key. Admin only.
    async fn set_plugin_settings(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        values: Vec<PluginSettingInput>,
    ) -> async_graphql::Result<Plugin> {
        let admin = access::require_admin(ctx)?;
        let registry = ctx
            .data::<Arc<PluginRegistry>>()
            .map_err(|_| async_graphql::Error::new("plugin registry not configured"))?;
        let changes = values.into_iter().map(|v| (v.key, v.value)).collect();
        registry
            .update_settings(
                &PluginId(plugin_id.clone()),
                changes,
                &admin.user_id.to_string(),
            )
            .await
            .map_err(|e| {
                if e.is_bad_input() {
                    gql_err(e)
                        .extend_with(|_, ext| ext.set("code", INVALID_PLUGIN_SETTING))
                } else {
                    tracing::warn!(plugin = %plugin_id, error = %e, "saving plugin settings failed");
                    async_graphql::Error::new("saving plugin settings failed")
                }
            })
    }

    /// Add a connection to a plugin that takes them (`id` null), or change
    /// one, and reload the plugin. Values are checked against its
    /// `connectionSchema` first; any that fails (`INVALID_PLUGIN_SETTING`)
    /// leaves everything unchanged. Returns the plugin. Admin only.
    async fn save_plugin_connection(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        connection: PluginConnectionInput,
    ) -> async_graphql::Result<Plugin> {
        let admin = access::require_admin(ctx)?;
        let registry = registry(ctx)?;
        let id = PluginId(plugin_id.clone());
        let changes = connection
            .values
            .into_iter()
            .map(|v| (v.key, v.value))
            .collect();
        registry
            .save_connection(
                &id,
                connection.id.as_deref(),
                &connection.name,
                changes,
                &admin.user_id.to_string(),
            )
            .await
            .map_err(|e| settings_error(&plugin_id, e))?;
        registry
            .get_plugin(&id)
            .map(|p| Plugin::from(p.as_ref()))
            .ok_or_else(|| async_graphql::Error::new("the plugin isn't loaded"))
    }

    /// Delete one of a plugin's connections and the secrets it held, and
    /// reload the plugin. Admin only.
    async fn delete_plugin_connection(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        id: String,
    ) -> async_graphql::Result<Plugin> {
        let admin = access::require_admin(ctx)?;
        let registry = registry(ctx)?;
        let plugin = PluginId(plugin_id.clone());
        registry
            .delete_connection(&plugin, &id, &admin.user_id.to_string())
            .await
            .map_err(|e| settings_error(&plugin_id, e))?;
        registry
            .get_plugin(&plugin)
            .map(|p| Plugin::from(p.as_ref()))
            .ok_or_else(|| async_graphql::Error::new("the plugin isn't loaded"))
    }

    /// Clear a plugin's key-value storage across all scopes and report what
    /// was removed. Doesn't change settings, secrets, tasks or library data.
    /// Admin only.
    async fn clear_plugin_storage(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
    ) -> async_graphql::Result<PluginKvUsage> {
        let admin = access::require_admin(ctx)?;
        let removed = ctx
            .data::<Arc<dyn Storage>>()?
            .clear_plugin_kv(&plugin_id)
            .await
            .map_err(gql_err)?;
        tracing::info!(
            plugin = %plugin_id,
            admin = %admin.user_id,
            records = removed.records,
            bytes = removed.bytes,
            "plugin storage cleared"
        );
        Ok(removed)
    }

    /// Delete what a plugin wrote to the library: its tags, and the
    /// collections it syncs that nobody detached. Watch state it imported
    /// is its users' own and stays. Works for a plugin that's no longer
    /// installed; one that still is writes its data again at its next sync.
    /// Admin only.
    async fn remove_plugin_data(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
    ) -> async_graphql::Result<PluginDataRemoval> {
        let admin = access::require_admin(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let removal = storage.remove_plugin_data(&plugin_id).await.map_err(|e| {
            tracing::warn!(plugin = %plugin_id, error = %e, "removing plugin data failed");
            async_graphql::Error::new("removing the plugin's data failed")
        })?;
        tracing::info!(
            plugin = %plugin_id,
            admin = %admin.user_id,
            tag_assignments = removal.tag_assignments,
            collections = removal.collections,
            "plugin data removed"
        );
        Ok(removal)
    }

    /// Enable or disable a plugin at runtime and persist the choice. When
    /// disabled, the plugin is unloaded immediately and stays off across
    /// server restarts. Plugins disabled in server config cannot be enabled
    /// here. Admin only.
    async fn set_plugin_enabled(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
        enabled: bool,
    ) -> async_graphql::Result<Plugin> {
        let admin = access::require_admin(ctx)?;
        let registry = registry(ctx)?;
        let plugin = registry
            .set_enabled(&PluginId(plugin_id.clone()), enabled)
            .await
            .map_err(gql_err)?;
        tracing::info!(
            plugin = %plugin_id,
            admin = %admin.user_id,
            enabled,
            "plugin runtime state changed"
        );
        Ok(plugin)
    }

    /// Re-instantiate an enabled plugin from disk, resetting its circuit
    /// breaker and instance restart counter. Admin only.
    async fn reload_plugin(
        &self,
        ctx: &Context<'_>,
        plugin_id: String,
    ) -> async_graphql::Result<Plugin> {
        let admin = access::require_admin(ctx)?;
        let registry = registry(ctx)?;
        let plugin = registry
            .reload(&PluginId(plugin_id.clone()))
            .await
            .map_err(gql_err)?;
        tracing::info!(
            plugin = %plugin_id,
            admin = %admin.user_id,
            "plugin reloaded"
        );
        Ok(plugin)
    }
}
