// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use async_graphql::{Context, Json, Object};
use noflex_storage::{Storage, domain::UserPreference};
use serde_json::Value;
use time::OffsetDateTime;

use crate::{
    error::gql_err, navigation_preferences, playback_preferences, users::authed_principal,
};

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

/// Keys a typed record owns, each with the mutation that sets it.
const TYPED: &[(&str, &str)] = &[
    (
        playback_preferences::KEY,
        "playback preferences are set with setPlaybackPreferences",
    ),
    (
        navigation_preferences::KEY,
        "navigation preferences are set with setNavigationPreferences",
    ),
    (
        noflex_plugin_host::requests::PREFERENCES_KEY,
        "request preferences are set with setRequestPreferences",
    ),
];

/// Refuse an empty key, and the keys typed records own.
fn check_key(key: &str) -> async_graphql::Result<()> {
    if key.is_empty() {
        return Err(async_graphql::Error::new("preference key is required"));
    }
    if let Some((_, message)) = TYPED.iter().find(|(typed, _)| *typed == key) {
        return Err(async_graphql::Error::new(*message));
    }
    Ok(())
}

#[derive(Default)]
pub struct PreferencesQuery;

#[Object]
impl PreferencesQuery {
    async fn preferences(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<UserPreference>> {
        let principal = authed_principal(ctx)?;
        let mut preferences = storage(ctx)?
            .list_user_preferences(principal.user_id)
            .await
            .map_err(gql_err)?;
        preferences.retain(|preference| !TYPED.iter().any(|(key, _)| *key == preference.key));
        Ok(preferences)
    }
}

#[derive(Default)]
pub struct PreferencesMutation;

#[Object]
impl PreferencesMutation {
    async fn set_preference(
        &self,
        ctx: &Context<'_>,
        key: String,
        value: Json<Value>,
    ) -> async_graphql::Result<UserPreference> {
        let principal = authed_principal(ctx)?;
        check_key(&key)?;
        let preference = UserPreference {
            user_id: principal.user_id,
            key,
            value,
            updated_at: OffsetDateTime::now_utc(),
        };
        storage(ctx)?
            .set_user_preference(&preference)
            .await
            .map_err(gql_err)?;
        Ok(preference)
    }

    /// Delete one of the caller's preferences. Returns it, or null when they
    /// hadn't set it.
    async fn delete_preference(
        &self,
        ctx: &Context<'_>,
        key: String,
    ) -> async_graphql::Result<Option<UserPreference>> {
        let principal = authed_principal(ctx)?;
        check_key(&key)?;
        let storage = storage(ctx)?;
        let preference = storage
            .list_user_preferences(principal.user_id)
            .await
            .map_err(gql_err)?
            .into_iter()
            .find(|preference| preference.key == key);
        let Some(preference) = preference else {
            return Ok(None);
        };
        let removed = storage
            .delete_user_preference(principal.user_id, &key)
            .await
            .map_err(gql_err)?;
        Ok(removed.then_some(preference))
    }
}
