// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::{BTreeMap, HashSet};

use noflex_core::{LibraryId, UserId};
use noflex_storage::{EventAudience, PluginGrant, domain::DurableTopic, error::StorageResult};
use turso::{Connection, Value};

use crate::{
    convert::{blob_to_uuid, col_blob, col_blob_opt, col_text, uuid_to_blob},
    error::{backend_msg, map_turso},
};

const LIBRARIES: &str = "SELECT plugin_id, kind, library_id FROM plugin_library_grants";
const USERS: &str = "SELECT plugin_id, kind, topic, user_id FROM plugin_user_grants";
const NAMED: &str =
    "SELECT plugin_id, kind, name, provider FROM plugin_named_grants ORDER BY position";

const MEDIA_READ: &str = "media_read";
const ANALYSIS: &str = "analysis";
const EVENT: &str = "event";
const PHOTOS_PREVIEW: &str = "photos_preview";
const PUBLIC_ROUTE: &str = "public_route";
const DURABLE_EVENT: &str = "durable_event";
const PROVIDER_ROUTE: &str = "provider_route";
const API_MOUNT: &str = "api_mount";

/// Which rows a grant replaces: its table, kind, and topic or contract.
enum Slot<'a> {
    Libraries(&'static str),
    Users(&'static str, &'a str),
    Named(&'static str, Option<&'a str>),
}

impl<'a> Slot<'a> {
    fn of(grant: &'a PluginGrant) -> Self {
        match grant {
            PluginGrant::MediaRead { .. } => Self::Libraries(MEDIA_READ),
            PluginGrant::Analysis { .. } => Self::Libraries(ANALYSIS),
            PluginGrant::UserEvents { topic, .. } => Self::Users(EVENT, topic),
            PluginGrant::PhotoPreviews { .. } => Self::Users(PHOTOS_PREVIEW, ""),
            PluginGrant::PublicRoutes { .. } => Self::Named(PUBLIC_ROUTE, None),
            PluginGrant::DurableEvents { .. } => Self::Named(DURABLE_EVENT, None),
            PluginGrant::ApiMounts { .. } => Self::Named(API_MOUNT, None),
            PluginGrant::ProviderRoute { contract, .. } => {
                Self::Named(PROVIDER_ROUTE, Some(contract))
            }
        }
    }

    async fn clear(&self, conn: &Connection, plugin: &str) -> StorageResult<()> {
        let plugin = Value::Text(plugin.to_owned());
        let text = |s: &str| Value::Text(s.to_owned());
        let (sql, params) = match *self {
            Self::Libraries(kind) => (
                "DELETE FROM plugin_library_grants WHERE plugin_id = ?1 AND kind = ?2",
                vec![plugin, text(kind)],
            ),
            Self::Users(kind, topic) => (
                "DELETE FROM plugin_user_grants WHERE plugin_id = ?1 AND kind = ?2 AND topic = ?3",
                vec![plugin, text(kind), text(topic)],
            ),
            Self::Named(kind, None) => (
                "DELETE FROM plugin_named_grants WHERE plugin_id = ?1 AND kind = ?2",
                vec![plugin, text(kind)],
            ),
            Self::Named(kind, Some(name)) => (
                "DELETE FROM plugin_named_grants WHERE plugin_id = ?1 AND kind = ?2 AND name = ?3",
                vec![plugin, text(kind), text(name)],
            ),
        };
        conn.execute(sql, params).await.map_err(map_turso)?;
        Ok(())
    }
}

/// Replace one slot of `plugin`'s grants. Run in a serial transaction: rows
/// reference users and libraries a concurrent delete could take.
pub(crate) async fn set(conn: &Connection, plugin: &str, grant: &PluginGrant) -> StorageResult<()> {
    let slot = Slot::of(grant);
    slot.clear(conn, plugin).await?;
    let id = || Value::Text(plugin.to_owned());
    let text = |s: &str| Value::Text(s.to_owned());
    let blob = |u: uuid::Uuid| Value::Blob(uuid_to_blob(u));
    match grant {
        PluginGrant::MediaRead { libraries } | PluginGrant::Analysis { libraries } => {
            let kind = if matches!(grant, PluginGrant::MediaRead { .. }) {
                MEDIA_READ
            } else {
                ANALYSIS
            };
            for library in unique(libraries) {
                conn.execute(
                    "INSERT INTO plugin_library_grants (plugin_id, kind, library_id) \
                     VALUES (?1, ?2, ?3)",
                    vec![id(), text(kind), blob(library.into_uuid())],
                )
                .await
                .map_err(map_turso)?;
            }
        }
        PluginGrant::UserEvents { topic, users } => {
            let users = match users {
                EventAudience::Everyone => vec![None],
                EventAudience::Users(users) => unique(users).into_iter().map(Some).collect(),
            };
            for user in users {
                insert_user(conn, plugin, EVENT, topic, user).await?;
            }
        }
        PluginGrant::PhotoPreviews { owners } => {
            for owner in unique(owners) {
                insert_user(conn, plugin, PHOTOS_PREVIEW, "", Some(owner)).await?;
            }
        }
        PluginGrant::PublicRoutes { routes } => {
            for route in unique(routes) {
                insert_named(conn, plugin, PUBLIC_ROUTE, route, "", 0).await?;
            }
            // A route's users' URLs die with its grant, rather than waking
            // again if it's ever granted back.
            super::plugin_webhooks::keep_only(conn, plugin, routes).await?;
        }
        PluginGrant::DurableEvents { topics } => {
            for topic in unique(topics) {
                insert_named(conn, plugin, DURABLE_EVENT, topic.as_str(), "", 0).await?;
            }
        }
        PluginGrant::ApiMounts { prefixes } => {
            for prefix in unique(prefixes) {
                insert_named(conn, plugin, API_MOUNT, prefix, "", 0).await?;
            }
        }
        PluginGrant::ProviderRoute {
            contract,
            providers,
        } => {
            for (position, provider) in unique(providers).into_iter().enumerate() {
                insert_named(
                    conn,
                    plugin,
                    PROVIDER_ROUTE,
                    contract,
                    provider,
                    position as i64,
                )
                .await?;
            }
        }
    }
    Ok(())
}

/// `items` without repeats, in first-seen order.
fn unique<T: Eq + std::hash::Hash>(items: &[T]) -> Vec<&T> {
    let mut seen = HashSet::new();
    items.iter().filter(|item| seen.insert(*item)).collect()
}

async fn insert_user(
    conn: &Connection,
    plugin: &str,
    kind: &str,
    topic: &str,
    user: Option<&UserId>,
) -> StorageResult<()> {
    let (scope, user) = match user {
        Some(user) => {
            let bytes = uuid_to_blob(user.into_uuid());
            (Value::Blob(bytes.clone()), Value::Blob(bytes))
        }
        None => (Value::Blob(Vec::new()), Value::Null),
    };
    conn.execute(
        "INSERT INTO plugin_user_grants (plugin_id, kind, topic, scope, user_id) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        vec![
            Value::Text(plugin.to_owned()),
            Value::Text(kind.to_owned()),
            Value::Text(topic.to_owned()),
            scope,
            user,
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

async fn insert_named(
    conn: &Connection,
    plugin: &str,
    kind: &str,
    name: &str,
    provider: &str,
    position: i64,
) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO plugin_named_grants (plugin_id, kind, name, provider, position) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        vec![
            Value::Text(plugin.to_owned()),
            Value::Text(kind.to_owned()),
            Value::Text(name.to_owned()),
            Value::Text(provider.to_owned()),
            Value::Integer(position),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// Every grant, grouped back into the slots [`set`] writes.
pub(crate) async fn list(conn: &Connection) -> StorageResult<Vec<(String, PluginGrant)>> {
    // Keyed by (plugin, kind, topic or contract) so each slot is one grant.
    let mut slots: BTreeMap<(String, &'static str, String), PluginGrant> = BTreeMap::new();

    let mut rows = conn.query(LIBRARIES, ()).await.map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let plugin = col_text(&row.get_value(0).map_err(map_turso)?)?.to_owned();
        let kind = kind(col_text(&row.get_value(1).map_err(map_turso)?)?)?;
        let library = LibraryId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(2).map_err(map_turso)?,
        )?)?);
        let grant = slots
            .entry((plugin, kind, String::new()))
            .or_insert_with(|| match kind {
                MEDIA_READ => PluginGrant::MediaRead { libraries: vec![] },
                _ => PluginGrant::Analysis { libraries: vec![] },
            });
        if let PluginGrant::MediaRead { libraries } | PluginGrant::Analysis { libraries } = grant {
            libraries.push(library);
        }
    }

    let mut rows = conn.query(USERS, ()).await.map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let plugin = col_text(&row.get_value(0).map_err(map_turso)?)?.to_owned();
        let kind = kind(col_text(&row.get_value(1).map_err(map_turso)?)?)?;
        let topic = col_text(&row.get_value(2).map_err(map_turso)?)?.to_owned();
        let user = col_blob_opt(&row.get_value(3).map_err(map_turso)?)?
            .map(|bytes| blob_to_uuid(&bytes).map(UserId::from_uuid))
            .transpose()?;
        let grant = slots
            .entry((plugin, kind, topic.clone()))
            .or_insert_with(|| match kind {
                EVENT => PluginGrant::UserEvents {
                    topic,
                    users: EventAudience::Users(vec![]),
                },
                _ => PluginGrant::PhotoPreviews { owners: vec![] },
            });
        match (grant, user) {
            (PluginGrant::UserEvents { users, .. }, None) => *users = EventAudience::Everyone,
            (
                PluginGrant::UserEvents {
                    users: EventAudience::Users(users),
                    ..
                },
                Some(user),
            ) => users.push(user),
            (PluginGrant::PhotoPreviews { owners }, Some(user)) => owners.push(user),
            _ => {}
        }
    }

    let mut rows = conn.query(NAMED, ()).await.map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let plugin = col_text(&row.get_value(0).map_err(map_turso)?)?.to_owned();
        let kind = kind(col_text(&row.get_value(1).map_err(map_turso)?)?)?;
        let name = col_text(&row.get_value(2).map_err(map_turso)?)?.to_owned();
        let provider = col_text(&row.get_value(3).map_err(map_turso)?)?.to_owned();
        match kind {
            PROVIDER_ROUTE => {
                let grant = slots
                    .entry((plugin, kind, name.clone()))
                    .or_insert_with(|| PluginGrant::ProviderRoute {
                        contract: name,
                        providers: vec![],
                    });
                if let PluginGrant::ProviderRoute { providers, .. } = grant {
                    providers.push(provider);
                }
            }
            API_MOUNT => {
                let grant = slots
                    .entry((plugin, kind, String::new()))
                    .or_insert_with(|| PluginGrant::ApiMounts { prefixes: vec![] });
                if let PluginGrant::ApiMounts { prefixes } = grant {
                    prefixes.push(name);
                }
            }
            PUBLIC_ROUTE => {
                let grant = slots
                    .entry((plugin, kind, String::new()))
                    .or_insert_with(|| PluginGrant::PublicRoutes { routes: vec![] });
                if let PluginGrant::PublicRoutes { routes } = grant {
                    routes.push(name);
                }
            }
            _ => {
                // A topic this build no longer replays grants nothing.
                let Some(topic) = DurableTopic::ALL.into_iter().find(|t| t.as_str() == name) else {
                    continue;
                };
                let grant = slots
                    .entry((plugin, kind, String::new()))
                    .or_insert_with(|| PluginGrant::DurableEvents { topics: vec![] });
                if let PluginGrant::DurableEvents { topics } = grant {
                    topics.push(topic);
                }
            }
        }
    }

    Ok(slots
        .into_iter()
        .map(|((plugin, _, _), grant)| (plugin, grant))
        .collect())
}

fn kind(text: &str) -> StorageResult<&'static str> {
    [
        MEDIA_READ,
        ANALYSIS,
        EVENT,
        PHOTOS_PREVIEW,
        PUBLIC_ROUTE,
        DURABLE_EVENT,
        PROVIDER_ROUTE,
        API_MOUNT,
    ]
    .into_iter()
    .find(|kind| *kind == text)
    .ok_or_else(|| backend_msg(format!("unknown plugin grant kind {text:?}")))
}
