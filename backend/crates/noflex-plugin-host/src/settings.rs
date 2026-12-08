// SPDX-License-Identifier: AGPL-3.0-only
//
// Plugin settings as the host resolves them: an administrator's value
// (storage) wins over the server's config.toml stanza or the secret files,
// which win over the manifest's default.

use std::collections::{BTreeMap, HashMap};

use async_graphql::{Enum, SimpleObject};
use noflex_storage::{domain::PluginSettingWrite, error::StorageError};
use thiserror::Error;

use crate::{
    HostError, PluginId, PluginManifest, SecretStore,
    manifest::{
        CONNECTIONS_KEY, ConnectionsSpec, SettingKind, SettingSpec, connection_secret_key,
        setting_string,
    },
};

/// The server's `[plugin.per_plugin_config.<id>]` stanzas, by plugin id.
pub type ConfigStanzas = HashMap<String, toml::Table>;

/// Where a setting's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
#[graphql(name = "PluginSettingSource")]
pub enum SettingSource {
    /// An administrator set it from the admin UI.
    Admin,
    /// The server's config.toml, or for a secret, a secret file.
    Config,
    /// The manifest's default.
    Default,
    Unset,
}

/// One setting a plugin's manifest declares, with its value now.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "PluginSetting")]
pub struct PluginSetting {
    pub key: String,
    pub label: String,
    pub description: Option<String>,
    pub kind: SettingKind,
    pub required: bool,
    /// The values a choice allows; empty for any other kind.
    pub choices: Vec<String>,
    pub default: Option<String>,
    /// The value in effect, as a string (`true`, `42`). Always null for a
    /// secret, whose value never leaves the server.
    pub value: Option<String>,
    pub is_set: bool,
    pub source: SettingSource,
}

/// Why [`PluginRegistry::update_settings`](crate::PluginRegistry::update_settings)
/// refused or failed.
#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("The plugin isn't loaded")]
    NotLoaded,
    #[error("The plugin has no setting “{0}”")]
    UnknownKey(String),
    /// The message leads with the setting's label, for showing as is.
    #[error("{label} {reason}")]
    Invalid {
        key: String,
        label: String,
        reason: String,
    },
    #[error("{label} is required")]
    Required { key: String, label: String },
    #[error("plugin settings need storage")]
    NoStorage,
    #[error("The plugin takes no connections")]
    NoConnections,
    #[error("The plugin has no connection “{0}”")]
    UnknownConnection(String),
    #[error("The plugin takes at most {0} connections")]
    TooManyConnections(u32),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Reload(#[from] HostError),
}

impl SettingsError {
    /// Whether the caller sent something the schema refuses, as opposed to
    /// the host failing.
    pub fn is_bad_input(&self) -> bool {
        matches!(
            self,
            Self::NotLoaded
                | Self::UnknownKey(_)
                | Self::Invalid { .. }
                | Self::Required { .. }
                | Self::NoConnections
                | Self::UnknownConnection(_)
                | Self::TooManyConnections(_)
        )
    }
}

/// The TOML document `host-config.read` hands `manifest`'s plugin: its
/// config.toml stanza with each non-secret setting replaced by the value in
/// `admin`, or filled from its default when neither sets it.
pub(crate) fn render(
    manifest: &PluginManifest,
    base: Option<&toml::Table>,
    admin: &BTreeMap<String, String>,
) -> String {
    let mut table = base.cloned().unwrap_or_default();
    for spec in manifest
        .settings
        .iter()
        .filter(|s| s.kind != SettingKind::Secret)
    {
        if let Some(raw) = admin.get(&spec.key) {
            match spec.parse_value(raw) {
                Ok(value) => {
                    table.insert(spec.key.clone(), value);
                    continue;
                }
                // A plugin update can change a setting's kind under a value
                // stored for the old one.
                Err(reason) => tracing::warn!(
                    plugin = %manifest.plugin_id,
                    key = %spec.key,
                    %reason,
                    "ignoring a stored setting that no longer fits its kind",
                ),
            }
        }
        if !table.contains_key(&spec.key)
            && let Some(default) = &spec.default
        {
            table.insert(spec.key.clone(), default.clone());
        }
    }
    if let Some(spec) = &manifest.connections {
        // Stored connections replace whatever config.toml lists; without
        // any, config.toml's `[[connections]]` pass through as written.
        let stored = stored_connections(admin);
        if !stored.is_empty() || !table.contains_key(CONNECTIONS_KEY) {
            let rendered = stored
                .iter()
                .map(|c| toml::Value::Table(c.render(spec)))
                .collect();
            table.insert(CONNECTIONS_KEY.to_string(), toml::Value::Array(rendered));
        }
    } else {
        table.remove(CONNECTIONS_KEY);
    }
    toml::to_string(&table).unwrap_or_else(|e| {
        tracing::warn!(plugin = %manifest.plugin_id, error = %e, "plugin config doesn't render");
        String::new()
    })
}

/// One server an administrator added under a manifest's `[connections]`,
/// as storage keeps it: its non-secret values as strings, keyed by field.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredConnection {
    /// A UUID the host mints; the guest addresses the connection by it.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
}

impl StoredConnection {
    /// The table the guest gets for this connection: `id`, `name`, then
    /// each non-secret field's typed value or default.
    fn render(&self, spec: &ConnectionsSpec) -> toml::Table {
        let mut table = toml::Table::new();
        table.insert("id".into(), toml::Value::String(self.id.clone()));
        table.insert("name".into(), toml::Value::String(self.name.clone()));
        for field in spec.fields.iter().filter(|f| f.kind != SettingKind::Secret) {
            let value = self
                .values
                .get(&field.key)
                .and_then(|raw| field.parse_value(raw).ok())
                .or_else(|| field.default.clone());
            if let Some(value) = value {
                table.insert(field.key.clone(), value);
            }
        }
        table
    }
}

/// The connections kept in an administrator's settings, in order.
pub(crate) fn stored_connections(admin: &BTreeMap<String, String>) -> Vec<StoredConnection> {
    admin
        .get(CONNECTIONS_KEY)
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

/// One connection as clients see it.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "PluginConnection")]
pub struct PluginConnection {
    pub id: String,
    pub name: String,
    /// Each field of the plugin's connection schema with its value here; a
    /// secret's value is never included, only whether it's set.
    pub values: Vec<PluginSetting>,
}

/// What each connection of a plugin holds, for drawing its form.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "PluginConnectionSchema")]
pub struct PluginConnectionSchema {
    pub label: String,
    pub description: Option<String>,
    pub max: u32,
    pub fields: Vec<PluginSetting>,
}

fn unset(spec: &SettingSpec) -> PluginSetting {
    PluginSetting {
        key: spec.key.clone(),
        label: spec.label.clone(),
        description: spec.description.clone(),
        kind: spec.kind,
        required: spec.required,
        choices: spec.choices.clone().unwrap_or_default(),
        default: spec.default_string(),
        value: None,
        is_set: false,
        source: SettingSource::Unset,
    }
}

/// `manifest`'s connection schema, or `None` when it takes none.
pub(crate) fn connection_schema(manifest: &PluginManifest) -> Option<PluginConnectionSchema> {
    let spec = manifest.connections.as_ref()?;
    Some(PluginConnectionSchema {
        label: spec.label.clone(),
        description: spec.description.clone(),
        max: spec.max,
        fields: spec.fields.iter().map(unset).collect(),
    })
}

/// Every stored connection of `manifest`'s plugin, resolved for clients.
/// `admin_secrets` are the secret keys storage holds for the plugin.
pub(crate) fn connections_view(
    manifest: &PluginManifest,
    admin: &BTreeMap<String, String>,
    admin_secrets: &[String],
) -> Vec<PluginConnection> {
    let Some(spec) = &manifest.connections else {
        return Vec::new();
    };
    stored_connections(admin)
        .into_iter()
        .map(|connection| {
            let values = spec
                .fields
                .iter()
                .map(|field| {
                    let mut setting = unset(field);
                    if field.kind == SettingKind::Secret {
                        let key = connection_secret_key(&connection.id, &field.key);
                        if admin_secrets.contains(&key) {
                            setting.source = SettingSource::Admin;
                        }
                    } else if let Some(raw) = connection
                        .values
                        .get(&field.key)
                        .filter(|raw| field.parse_value(raw).is_ok())
                    {
                        setting.value = Some(raw.clone());
                        setting.source = SettingSource::Admin;
                    } else if let Some(default) = field.default_string() {
                        setting.value = Some(default);
                        setting.source = SettingSource::Default;
                    }
                    setting.is_set = setting.source != SettingSource::Unset;
                    setting
                })
                .collect();
            PluginConnection {
                id: connection.id,
                name: connection.name,
                values,
            }
        })
        .collect()
}

/// What saving one connection writes: the connection list with it added or
/// replaced, and its secret fields. `id` names the connection to replace,
/// or `None` to add one under a new id. Absent fields keep their value
/// when replacing; a `None` or empty value clears it, which a required
/// field without a default refuses.
pub(crate) fn plan_connection(
    manifest: &PluginManifest,
    admin: &BTreeMap<String, String>,
    admin_secrets: &[String],
    id: Option<&str>,
    name: &str,
    changes: Vec<(String, Option<String>)>,
) -> Result<(String, Vec<PluginSettingWrite>), SettingsError> {
    let spec = manifest
        .connections
        .as_ref()
        .ok_or(SettingsError::NoConnections)?;
    let mut list = stored_connections(admin);
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(SettingsError::Invalid {
            key: "name".into(),
            label: "Name".into(),
            reason: "must be between 1 and 64 characters".into(),
        });
    }
    let index = match id {
        Some(id) => Some(
            list.iter()
                .position(|c| c.id == id)
                .ok_or_else(|| SettingsError::UnknownConnection(id.to_string()))?,
        ),
        None if list.len() >= spec.max as usize => {
            return Err(SettingsError::TooManyConnections(spec.max));
        }
        None => None,
    };
    if list
        .iter()
        .enumerate()
        .any(|(i, c)| Some(i) != index && c.name.eq_ignore_ascii_case(name))
    {
        return Err(SettingsError::Invalid {
            key: "name".into(),
            label: "Name".into(),
            reason: "is already used by another connection".into(),
        });
    }
    let mut connection = match index {
        Some(i) => list[i].clone(),
        None => StoredConnection {
            id: uuid::Uuid::now_v7().to_string(),
            name: String::new(),
            values: BTreeMap::new(),
        },
    };
    connection.name = name.to_string();
    let mut writes = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (key, value) in changes {
        let field = spec
            .field(&key)
            .ok_or_else(|| SettingsError::UnknownKey(key.clone()))?;
        let invalid = |reason: &str| SettingsError::Invalid {
            key: key.clone(),
            label: field.label.clone(),
            reason: reason.to_string(),
        };
        if seen.contains(&key) {
            return Err(invalid("is listed twice"));
        }
        seen.push(key.clone());
        let value = match value.filter(|v| !v.is_empty()) {
            Some(raw) if raw.len() > crate::dispatch::MAX_SECRET_VALUE_BYTES => {
                return Err(invalid("is too long"));
            }
            Some(raw) => Some(setting_string(
                &field.parse_value(&raw).map_err(|reason| invalid(&reason))?,
            )),
            None => None,
        };
        if field.kind == SettingKind::Secret {
            writes.push(PluginSettingWrite {
                key: connection_secret_key(&connection.id, &key),
                value,
                secret: true,
            });
        } else {
            match value {
                Some(value) => connection.values.insert(key, value),
                None => connection.values.remove(&key),
            };
        }
    }
    for field in spec.fields.iter().filter(|f| f.required) {
        let set = if field.kind == SettingKind::Secret {
            let key = connection_secret_key(&connection.id, &field.key);
            match writes.iter().find(|w| w.key == key) {
                Some(write) => write.value.is_some(),
                None => admin_secrets.contains(&key),
            }
        } else {
            connection.values.contains_key(&field.key) || field.default.is_some()
        };
        if !set {
            return Err(SettingsError::Required {
                key: field.key.clone(),
                label: field.label.clone(),
            });
        }
    }
    let id = connection.id.clone();
    match index {
        Some(i) => list[i] = connection,
        None => list.push(connection),
    }
    writes.push(list_write(&list));
    Ok((id, writes))
}

/// What deleting connection `id` writes: the list without it, and every
/// secret it held cleared.
pub(crate) fn plan_connection_delete(
    manifest: &PluginManifest,
    admin: &BTreeMap<String, String>,
    id: &str,
) -> Result<Vec<PluginSettingWrite>, SettingsError> {
    let spec = manifest
        .connections
        .as_ref()
        .ok_or(SettingsError::NoConnections)?;
    let mut list = stored_connections(admin);
    let before = list.len();
    list.retain(|c| c.id != id);
    if list.len() == before {
        return Err(SettingsError::UnknownConnection(id.to_string()));
    }
    let mut writes: Vec<PluginSettingWrite> = spec
        .fields
        .iter()
        .filter(|f| f.kind == SettingKind::Secret)
        .map(|f| PluginSettingWrite {
            key: connection_secret_key(id, &f.key),
            value: None,
            secret: true,
        })
        .collect();
    writes.push(list_write(&list));
    Ok(writes)
}

fn list_write(list: &[StoredConnection]) -> PluginSettingWrite {
    PluginSettingWrite {
        key: CONNECTIONS_KEY.to_string(),
        value: (!list.is_empty())
            .then(|| serde_json::to_string(list).unwrap_or_else(|_| "[]".into())),
        secret: false,
    }
}

/// Every setting `manifest` declares, resolved the way [`render`] and
/// `host-secrets.read` resolve them.
pub(crate) fn view(
    manifest: &PluginManifest,
    base: Option<&toml::Table>,
    admin: &BTreeMap<String, String>,
    admin_secrets: &[String],
    files: &SecretStore,
) -> Vec<PluginSetting> {
    let id = PluginId(manifest.plugin_id.clone());
    manifest
        .settings
        .iter()
        .map(|spec| {
            let (value, source) = if spec.kind == SettingKind::Secret {
                let source = if admin_secrets.contains(&spec.key) {
                    SettingSource::Admin
                } else if files.read(&id, &spec.key, &manifest.secrets_read).is_some() {
                    SettingSource::Config
                } else {
                    SettingSource::Unset
                };
                (None, source)
            } else if let Some(raw) = admin
                .get(&spec.key)
                .filter(|raw| spec.parse_value(raw).is_ok())
            {
                (Some(raw.clone()), SettingSource::Admin)
            } else if let Some(value) = base.and_then(|b| b.get(&spec.key)) {
                (Some(setting_string(value)), SettingSource::Config)
            } else if let Some(default) = spec.default_string() {
                (Some(default), SettingSource::Default)
            } else {
                (None, SettingSource::Unset)
            };
            PluginSetting {
                key: spec.key.clone(),
                label: spec.label.clone(),
                description: spec.description.clone(),
                kind: spec.kind,
                required: spec.required,
                choices: spec.choices.clone().unwrap_or_default(),
                default: spec.default_string(),
                value,
                is_set: source != SettingSource::Unset,
                source,
            }
        })
        .collect()
}

/// Check `changes` against `manifest`'s schema and turn them into storage
/// writes. A `None` or empty value clears the key, which a required setting
/// allows only while config.toml, a secret file or its default still
/// supplies one.
pub(crate) fn plan(
    manifest: &PluginManifest,
    base: Option<&toml::Table>,
    files: &SecretStore,
    changes: Vec<(String, Option<String>)>,
) -> Result<Vec<PluginSettingWrite>, SettingsError> {
    let id = PluginId(manifest.plugin_id.clone());
    let mut writes: Vec<PluginSettingWrite> = Vec::with_capacity(changes.len());
    for (key, value) in changes {
        let Some(spec) = manifest.setting(&key) else {
            return Err(SettingsError::UnknownKey(key));
        };
        let invalid = |reason: &str| SettingsError::Invalid {
            key: key.clone(),
            label: spec.label.clone(),
            reason: reason.to_string(),
        };
        if writes.iter().any(|w| w.key == key) {
            return Err(invalid("is listed twice"));
        }
        let secret = spec.kind == SettingKind::Secret;
        let value = match value.filter(|v| !v.is_empty()) {
            Some(raw) if raw.len() > crate::dispatch::MAX_SECRET_VALUE_BYTES => {
                return Err(invalid("is too long"));
            }
            Some(raw) => Some(setting_string(
                &spec.parse_value(&raw).map_err(|reason| invalid(&reason))?,
            )),
            None => {
                let supplied = if secret {
                    files.read(&id, &key, &manifest.secrets_read).is_some()
                } else {
                    base.is_some_and(|b| b.contains_key(&key)) || spec.default.is_some()
                };
                if spec.required && !supplied {
                    return Err(SettingsError::Required {
                        key,
                        label: spec.label.clone(),
                    });
                }
                None
            }
        };
        writes.push(PluginSettingWrite { key, value, secret });
    }
    Ok(writes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> PluginManifest {
        PluginManifest::from_bytes(
            br#"
                manifest_version = 1
                plugin_id = "webhook"
                display_name = "Webhook"
                version = "0.1.0"
                noflex_api_version = "0.1"
                capabilities = ["secrets.read"]
                secrets_read = ["auth_token"]

                [[settings]]
                key = "url"
                label = "URL"
                kind = "url"
                required = true

                [[settings]]
                key = "retries"
                label = "Retries"
                kind = "integer"
                default = 3

                [[settings]]
                key = "auth_token"
                label = "Token"
                kind = "secret"
            "#,
        )
        .unwrap()
    }

    fn table(raw: &str) -> toml::Table {
        toml::from_str(raw).unwrap()
    }

    #[test]
    fn admin_values_win_over_config_and_defaults_fill_the_rest() {
        let base = table("url = \"https://config.example\"\nunrelated = 1\n");
        let admin = BTreeMap::from([("url".to_string(), "https://admin.example".to_string())]);
        let rendered: toml::Table =
            toml::from_str(&render(&manifest(), Some(&base), &admin)).unwrap();
        assert_eq!(rendered["url"].as_str(), Some("https://admin.example"));
        assert_eq!(rendered["retries"].as_integer(), Some(3), "typed default");
        assert_eq!(rendered["unrelated"].as_integer(), Some(1), "stanza kept");
        assert!(!rendered.contains_key("auth_token"), "secrets stay out");

        let rendered: toml::Table =
            toml::from_str(&render(&manifest(), Some(&base), &BTreeMap::new())).unwrap();
        assert_eq!(rendered["url"].as_str(), Some("https://config.example"));
    }

    #[test]
    fn view_says_where_each_value_comes_from() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("webhook.toml"), "auth_token = \"t\"").unwrap();
        let files = SecretStore::with_tiers(vec![dir.path().to_path_buf()]);
        let base = table("url = \"https://config.example\"");
        let view = view(&manifest(), Some(&base), &BTreeMap::new(), &[], &files);
        let source = |key: &str| view.iter().find(|s| s.key == key).unwrap();
        assert_eq!(source("url").source, SettingSource::Config);
        assert_eq!(source("retries").source, SettingSource::Default);
        assert_eq!(source("retries").value.as_deref(), Some("3"));
        let token = source("auth_token");
        assert_eq!(
            (token.source, token.value.as_deref()),
            (SettingSource::Config, None)
        );

        let admin_set = ["auth_token".to_string()];
        let view = super::view(&manifest(), None, &BTreeMap::new(), &admin_set, &files);
        let token = view.iter().find(|s| s.key == "auth_token").unwrap();
        assert_eq!(
            (token.source, token.is_set, token.value.as_deref()),
            (SettingSource::Admin, true, None),
            "an admin secret shadows the file and is never shown"
        );
        let url = view.iter().find(|s| s.key == "url").unwrap();
        assert_eq!((url.source, url.is_set), (SettingSource::Unset, false));
    }

    #[test]
    fn plan_checks_values_and_required_fallbacks() {
        let files = SecretStore::with_tiers(vec![]);
        let plan = |base: Option<&toml::Table>, changes: &[(&str, Option<&str>)]| {
            plan(
                &manifest(),
                base,
                &files,
                changes
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
                    .collect(),
            )
        };
        let writes = plan(
            None,
            &[
                ("url", Some(" https://a.example ")),
                ("auth_token", Some("s")),
            ],
        )
        .expect("valid");
        assert_eq!(writes[0].value.as_deref(), Some("https://a.example"));
        assert!(writes[1].secret);

        assert!(matches!(
            plan(None, &[("nope", Some("x"))]),
            Err(SettingsError::UnknownKey(_))
        ));
        assert!(matches!(
            plan(None, &[("retries", Some("many"))]),
            Err(SettingsError::Invalid { .. })
        ));
        assert!(matches!(
            plan(None, &[("url", None)]),
            Err(SettingsError::Required { .. })
        ));
        assert!(matches!(
            plan(None, &[("url", Some(""))]),
            Err(SettingsError::Required { .. })
        ));
        let base = table("url = \"https://config.example\"");
        assert!(
            plan(Some(&base), &[("url", None)]).is_ok(),
            "config.toml still sets it"
        );
        assert!(matches!(
            plan(None, &[("retries", Some("1")), ("retries", None)]),
            Err(SettingsError::Invalid { .. })
        ));
    }

    fn arr_manifest() -> PluginManifest {
        PluginManifest::from_bytes(
            br#"
                manifest_version = 1
                plugin_id = "sonarr"
                display_name = "Sonarr"
                version = "0.1.0"
                noflex_api_version = "0.1"
                capabilities = ["secrets.read"]
                secrets_read = ["api_key"]

                [connections]
                label = "Server"
                max = 2

                [[connections.fields]]
                key = "url"
                label = "URL"
                kind = "url"
                required = true

                [[connections.fields]]
                key = "api_key"
                label = "API key"
                kind = "secret"
                required = true

                [[connections.fields]]
                key = "is_4k"
                label = "4K"
                kind = "boolean"
                default = false
            "#,
        )
        .unwrap()
    }

    fn apply(
        admin: &mut BTreeMap<String, String>,
        secrets: &mut Vec<String>,
        writes: &[PluginSettingWrite],
    ) {
        for w in writes {
            match (w.secret, &w.value) {
                (true, Some(_)) => secrets.push(w.key.clone()),
                (true, None) => secrets.retain(|k| k != &w.key),
                (false, Some(v)) => {
                    admin.insert(w.key.clone(), v.clone());
                }
                (false, None) => {
                    admin.remove(&w.key);
                }
            }
        }
    }

    #[test]
    fn connections_render_with_defaults_and_keep_secrets_apart() {
        let manifest = arr_manifest();
        let (mut admin, mut secrets) = (BTreeMap::new(), Vec::new());
        let values = |url: &str| {
            vec![
                ("url".to_string(), Some(url.to_string())),
                ("api_key".to_string(), Some("k".to_string())),
            ]
        };
        let (first, writes) = plan_connection(
            &manifest,
            &admin,
            &secrets,
            None,
            "Main",
            values("https://a.example"),
        )
        .expect("valid");
        apply(&mut admin, &mut secrets, &writes);
        assert_eq!(secrets, [connection_secret_key(&first, "api_key")]);

        let rendered: toml::Table = toml::from_str(&render(&manifest, None, &admin)).unwrap();
        let list = rendered[CONNECTIONS_KEY].as_array().unwrap();
        let only = list[0].as_table().unwrap();
        assert_eq!(only["id"].as_str(), Some(first.as_str()));
        assert_eq!(only["url"].as_str(), Some("https://a.example"));
        assert_eq!(only["is_4k"].as_bool(), Some(false), "typed default");
        assert!(!only.contains_key("api_key"), "secrets stay out of config");

        assert!(
            matches!(
                plan_connection(
                    &manifest,
                    &admin,
                    &secrets,
                    None,
                    "main",
                    values("https://b.example")
                ),
                Err(SettingsError::Invalid { .. })
            ),
            "names are unique"
        );
        let (_, writes) = plan_connection(
            &manifest,
            &admin,
            &secrets,
            None,
            "4K",
            values("https://b.example"),
        )
        .unwrap();
        apply(&mut admin, &mut secrets, &writes);
        assert!(matches!(
            plan_connection(
                &manifest,
                &admin,
                &secrets,
                None,
                "Third",
                values("https://c.example")
            ),
            Err(SettingsError::TooManyConnections(2))
        ));

        // Leaving a field out keeps it; the secret stays set.
        let (_, writes) = plan_connection(
            &manifest,
            &admin,
            &secrets,
            Some(&first),
            "Main",
            vec![("is_4k".into(), Some("true".into()))],
        )
        .unwrap();
        apply(&mut admin, &mut secrets, &writes);
        let view = connections_view(&manifest, &admin, &secrets);
        let main = &view[0];
        let field = |key: &str| main.values.iter().find(|v| v.key == key).unwrap();
        assert_eq!(field("url").value.as_deref(), Some("https://a.example"));
        assert_eq!(field("is_4k").value.as_deref(), Some("true"));
        assert!(field("api_key").is_set && field("api_key").value.is_none());

        let writes = plan_connection_delete(&manifest, &admin, &first).unwrap();
        apply(&mut admin, &mut secrets, &writes);
        assert_eq!(connections_view(&manifest, &admin, &secrets).len(), 1);
        assert!(!secrets.contains(&connection_secret_key(&first, "api_key")));
    }

    #[test]
    fn a_connection_needs_its_required_fields() {
        let manifest = arr_manifest();
        let admin = BTreeMap::new();
        assert!(matches!(
            plan_connection(
                &manifest,
                &admin,
                &[],
                None,
                "Main",
                vec![("url".into(), Some("https://a.example".into()))]
            ),
            Err(SettingsError::Required { .. })
        ));
        assert!(matches!(
            plan_connection(
                &manifest,
                &admin,
                &[],
                None,
                "Main",
                vec![("url".into(), Some("ftp://x".into()))]
            ),
            Err(SettingsError::Invalid { .. })
        ));
    }
}
