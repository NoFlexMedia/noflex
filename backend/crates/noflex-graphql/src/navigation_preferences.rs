// SPDX-License-Identifier: AGPL-3.0-only

//! The viewer's navigation: the order of the destinations every client's
//! sidebar, rail and phone bar shows, and which they've hidden. One typed
//! record kept in `user_preferences` under [`KEY`], which the generic
//! preference API refuses, so the web and the app always agree on it.

use std::sync::Arc;

use async_graphql::{Context, InputObject, Json, Object, SimpleObject};
use noflex_core::UserId;
use noflex_storage::{Storage, domain::UserPreference};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{error::gql_err, users::authed_principal};

/// The `user_preferences` key the record lives under.
pub(crate) const KEY: &str = "navigation";

/// The destination that always comes first and never hides.
const HOME: &str = "home";
/// More ids than any client has destinations; past it, the rest are noise.
const MAX_IDS: usize = 64;
const MAX_ID_LEN: usize = 64;

/// The viewer's own arrangement of the navigation, on every device they
/// use. Ids are the clients' stable names for destinations: `home`,
/// `search`, `discover`, `photos`, `collections`, `live-tv`,
/// `watch-together`, and `category:` with a `ContentCategory` for each
/// category (`category:MOVIES`). A client ignores ids it doesn't know,
/// puts a destination the order leaves out where it goes by default (after
/// the destination it follows by default), and skips one that isn't
/// available to the viewer. `home` always comes first and is never hidden.
/// Both lists empty is the default arrangement.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[serde(default, rename_all = "camelCase")]
pub struct NavigationPreferences {
    /// The destinations in the viewer's order.
    pub order: Vec<String>,
    /// The destinations the viewer has hidden.
    pub hidden: Vec<String>,
}

/// A change to the viewer's navigation: fields left out keep their value;
/// empty lists put the default back.
#[derive(Debug, Default, InputObject)]
pub struct NavigationPreferencesInput {
    pub order: Option<Vec<String>>,
    pub hidden: Option<Vec<String>>,
}

impl NavigationPreferences {
    fn apply(&mut self, change: NavigationPreferencesInput) {
        if let Some(order) = change.order {
            self.order = ids_of(order);
            // Home leads, so an order that names it puts it first.
            if let Some(at) = self.order.iter().position(|id| id == HOME) {
                let home = self.order.remove(at);
                self.order.insert(0, home);
            }
        }
        if let Some(hidden) = change.hidden {
            self.hidden = ids_of(hidden);
            self.hidden.retain(|id| id != HOME);
        }
    }
}

/// `ids` trimmed, without blanks, repeats or anything too long to be an
/// id, and no more than [`MAX_IDS`] of them.
fn ids_of(ids: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::with_capacity(ids.len().min(MAX_IDS));
    for id in ids {
        let id = id.trim();
        if !id.is_empty() && id.len() <= MAX_ID_LEN && !kept.iter().any(|seen| seen == id) {
            kept.push(id.to_string());
        }
        if kept.len() == MAX_IDS {
            break;
        }
    }
    kept
}

/// The user's navigation, or the default when they've set none. A read that
/// fails is logged and reads as the default, so navigation always draws.
async fn navigation_preferences(storage: &Arc<dyn Storage>, user: UserId) -> NavigationPreferences {
    match storage.list_user_preferences(user).await {
        Ok(preferences) => preferences
            .into_iter()
            .find(|preference| preference.key == KEY)
            .and_then(|preference| serde_json::from_value(preference.value.0).ok())
            .unwrap_or_default(),
        Err(error) => {
            tracing::warn!(%user, %error, "navigation preferences unreadable");
            NavigationPreferences::default()
        }
    }
}

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

#[derive(Default)]
pub struct NavigationPreferencesQuery;

#[Object]
impl NavigationPreferencesQuery {
    /// The caller's arrangement of the navigation.
    async fn navigation_preferences(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<NavigationPreferences> {
        let principal = authed_principal(ctx)?;
        Ok(navigation_preferences(storage(ctx)?, principal.user_id).await)
    }
}

#[derive(Default)]
pub struct NavigationPreferencesMutation;

#[Object]
impl NavigationPreferencesMutation {
    /// Change the caller's arrangement of the navigation. Fields left out
    /// keep their value; empty lists put the default back. Returns the
    /// whole record.
    async fn set_navigation_preferences(
        &self,
        ctx: &Context<'_>,
        input: NavigationPreferencesInput,
    ) -> async_graphql::Result<NavigationPreferences> {
        let principal = authed_principal(ctx)?;
        let storage = storage(ctx)?;
        let mut preferences = navigation_preferences(storage, principal.user_id).await;
        preferences.apply(input);
        let value = serde_json::to_value(&preferences).map_err(gql_err)?;
        storage
            .set_user_preference(&UserPreference {
                user_id: principal.user_id,
                key: KEY.to_string(),
                value: Json(value),
                updated_at: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(gql_err)?;
        Ok(preferences)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_leads_and_never_hides() {
        let mut preferences = NavigationPreferences::default();
        preferences.apply(NavigationPreferencesInput {
            order: Some(vec![
                "search".into(),
                " home ".into(),
                "".into(),
                "search".into(),
                "category:MOVIES".into(),
            ]),
            hidden: Some(vec!["home".into(), "discover".into()]),
        });
        assert_eq!(preferences.order, ["home", "search", "category:MOVIES"]);
        assert_eq!(preferences.hidden, ["discover"]);

        preferences.apply(NavigationPreferencesInput {
            hidden: Some(Vec::new()),
            ..Default::default()
        });
        assert_eq!(
            preferences.order,
            ["home", "search", "category:MOVIES"],
            "left out, kept"
        );
        assert!(preferences.hidden.is_empty());
    }

    #[test]
    fn ids_are_bounded() {
        let many: Vec<String> = (0..200).map(|n| format!("id{n}")).collect();
        assert_eq!(ids_of(many).len(), MAX_IDS);
        assert!(ids_of(vec!["x".repeat(MAX_ID_LEN + 1)]).is_empty());
    }
}
