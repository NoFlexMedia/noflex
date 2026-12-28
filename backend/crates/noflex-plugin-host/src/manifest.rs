// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

use async_graphql::Enum;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    HostError,
    events::{EventPublication, EventSubscription},
};

const MANIFEST_VERSION: u32 = 1;
const CAPABILITIES: &[&str] = &[
    "analysis.request",
    "assets.read",
    "inference.run",
    "storage.plugin",
    "storage.user",
    "providers.call",
    "background",
    "events.publish",
    "events.subscribe",
    "http.egress",
    "http.private-network",
    "library.collections.write",
    "library.tags.write",
    "media.read",
    "music.read",
    "music.write",
    "photos.preview",
    "secrets.read",
    "user-secrets.read",
    "user-secrets.write",
    "user-state.read",
    "user-state.write",
];

/// Longest tag namespace a plugin may claim.
const MAX_NAMESPACE_BYTES: usize = 64;

/// The `noflex:manifest` custom section payload, expected as UTF-8 TOML.
///
/// Embedded into the `.wasm` component by build tooling (`wasm-tools
/// custom-section add`). Reading it does **not** instantiate the component;
/// the host can reject incompatible plugins before paying instantiation cost.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub manifest_version: u32,
    pub plugin_id: String,
    pub display_name: String,
    pub version: String,
    /// `MAJOR.MINOR`, e.g. `"0.1"`. Pre-1.0 the host requires an exact
    /// match with its own API version; see [`Self::check_api_compat`].
    pub noflex_api_version: String,
    #[serde(default)]
    pub hooks: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Versioned custom contracts served by the `provider-operations` export.
    #[serde(default)]
    pub providers: Vec<crate::ProviderContract>,
    /// Deliberately serve custom contracts using this plugin's own service
    /// credentials and existing egress, storage and inference permissions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub provider_service: bool,
    /// Contracts needed by this plugin; declarations do not grant access.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provider_dependencies: Vec<crate::ProviderDependency>,
    /// Versioned contracts implemented by `analysis-provider`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub analysis: Vec<crate::analysis::AnalysisClaim>,
    /// Explicit version-1 topics for `event-consumer`. No wildcard; a
    /// subscription is not permission to receive a linked user's events.
    #[serde(default)]
    pub events: Vec<String>,
    /// Exact topic versions, optionally narrowed to a built-in event's scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub event_subscriptions: Vec<EventSubscription>,
    /// Allow compatible transient occurrences to share an `on-event` call.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub event_batching: bool,
    /// Custom topics and schema versions owned by this plugin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub event_publications: Vec<EventPublication>,
    #[serde(default)]
    pub http_egress_hosts: Vec<String>,
    #[serde(default)]
    pub secrets_read: Vec<String>,
    /// Per-user secret keys the plugin may read via
    /// `host-secrets.read-for-user` (tokens persisted at `user-link`
    /// time). Same allowlist semantics as `secrets_read`.
    #[serde(default)]
    pub user_secrets_read: Vec<String>,
    /// Per-user secret keys the plugin may write via
    /// `host-secrets.write-for-user` (e.g. refreshed OAuth tokens).
    /// Distinct from the read allowlist: reading a token back does not
    /// imply license to overwrite it.
    #[serde(default)]
    pub user_secrets_write: Vec<String>,
    /// Tag namespaces this plugin writes through `host-tags.set-tags`,
    /// which no other loaded plugin may claim. Requires
    /// `library.tags.write`; a core namespace
    /// ([`noflex_storage::domain::CORE_TAG_NAMESPACES`]) fails the load.
    #[serde(default)]
    pub tag_namespaces: Vec<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    /// Per-hook priority defaults. Server config can override per-WorkKind.
    #[serde(default)]
    pub priority: BTreeMap<String, i32>,
    /// Also ask this metadata provider, by the ids a work carries, to fill
    /// in what the provider that matched the work left empty
    /// (`MetadataService::fill_in`). Requires the `metadata` hook.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub enrich: bool,
    /// Per-hook, per-work-kind priority defaults (`hook -> kind ->
    /// priority`, kinds in kebab case) that beat [`Self::priority`] for
    /// those kinds, as a TV provider whose episode numbering libraries
    /// follow leads for seasons and episodes. Server config and admin
    /// overrides still win.
    #[serde(default)]
    pub priority_by_kind: BTreeMap<String, BTreeMap<String, i32>>,
    /// Per-hook call deadline overrides in seconds (wall clock, measured
    /// from when the instance starts the call). Each entry applies to its
    /// own hook only; unlisted hooks keep the engine default.
    #[serde(default)]
    pub deadlines_secs: BTreeMap<String, u32>,
    /// Per-plugin memory cap override (MB). Default 64.
    #[serde(default)]
    pub memory_limit_mb: Option<u32>,
    /// Declarative background-task registrations. The schedule is part of
    /// the manifest so it is auditable before the plugin ever runs; the
    /// host invokes `background.run-task` on the plugin's single instance.
    /// Requires the `background` capability.
    #[serde(default)]
    pub tasks: Vec<TaskRegistration>,
    /// Routes exposed only to authenticated requests in the plugin's namespace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<crate::http_routes::RouteSpec>,
    /// An API served at the server's `/{prefix}/` for apps outside NoFlex,
    /// once an administrator grants it. Required with the `api-mount` hook
    /// and allowed only with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_mount: Option<crate::api_mount::ApiMountSpec>,
    /// Embedding identity claim. Required when `hooks` includes
    /// `embedder`: the host namespaces stored vectors by `namespace`,
    /// records `model_id` alongside them, and rejects `embed` results
    /// whose vector length differs from `dimensions`.
    #[serde(default)]
    pub embedding: Option<EmbeddingClaim>,
    /// What the models it runs through `host-inference` need of the hardware.
    #[serde(default)]
    pub inference: InferenceNeeds,
    /// Settings an administrator can edit from the admin UI, each a
    /// top-level key of the plugin's config stanza (or, for a
    /// [`SettingKind::Secret`], a key of `secrets_read`). Validated by
    /// [`Self::check_contract`].
    #[serde(default)]
    pub settings: Vec<SettingSpec>,
    /// Servers an administrator can add any number of, each with the same
    /// fields (one plugin serving several Sonarr instances). Validated by
    /// [`Self::check_contract`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connections: Option<ConnectionsSpec>,
    /// The external-id namespaces this plugin issues as its own, and how
    /// each is shown: core's (`isbn`, `asin`, `imdb`) may be described too,
    /// over core's own. Where two loaded plugins describe one, the one of
    /// higher priority is shown. Validated by [`Self::check_contract`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub id_namespaces: Vec<IdNamespaceSpec>,
    /// The rating sources this plugin reports, how each is shown, and where
    /// it ranks for a work's single rating unless configuration says
    /// otherwise. Validated by [`Self::check_contract`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rating_sources: Vec<RatingSourceSpec>,
}

/// One `[[id_namespaces]]` entry of a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdNamespaceSpec {
    /// Lowercase ASCII letters, digits and inner hyphens (`tmdb`).
    pub namespace: String,
    #[serde(flatten)]
    pub described: noflex_core::IdNamespace,
}

/// One `[[rating_sources]]` entry of a manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RatingSourceSpec {
    /// The slug its ratings carry (`imdb`, `rotten-tomatoes`).
    pub source: String,
    #[serde(flatten)]
    pub shown: noflex_core::RatingSourceInfo,
    /// Counts toward a work's single rating: a community score, not a
    /// critics' aggregate or a share of positive reviews.
    #[serde(default = "default_true")]
    pub community: bool,
    /// Where it ranks among community sources, lowest first.
    #[serde(default)]
    pub rank: i32,
}

fn default_true() -> bool {
    true
}

/// The `[connections]` table of a manifest: what each connection an
/// administrator adds holds. The guest reads them from `host-config.read`
/// under [`CONNECTIONS_KEY`], and a secret field of one with
/// `host-secrets.read("connection/<id>/<field>")`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionsSpec {
    /// What one connection is called in the admin UI ("Server"), sentence case.
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    /// How many an administrator can add.
    #[serde(default = "ConnectionsSpec::default_max")]
    pub max: u32,
    /// Each connection's fields, as `[[settings]]` entries. A secret field's
    /// key must be in `secrets_read`.
    pub fields: Vec<SettingSpec>,
}

impl ConnectionsSpec {
    /// The most any manifest may allow.
    pub const LIMIT: u32 = 32;

    fn default_max() -> u32 {
        8
    }

    /// The field `key` names.
    pub fn field(&self, key: &str) -> Option<&SettingSpec> {
        self.fields.iter().find(|f| f.key == key)
    }
}

/// The reserved config key connections arrive under, and the settings key
/// storage keeps them in.
pub const CONNECTIONS_KEY: &str = "connections";

/// The secret key a connection's secret field is read and stored under.
pub fn connection_secret_key(connection: &str, field: &str) -> String {
    format!("connection/{connection}/{field}")
}

/// The connection and field a [`connection_secret_key`] names.
pub fn parse_connection_secret_key(key: &str) -> Option<(&str, &str)> {
    let rest = key.strip_prefix("connection/")?;
    let (connection, field) = rest.split_once('/')?;
    (!connection.is_empty() && !field.is_empty() && !field.contains('/'))
        .then_some((connection, field))
}

/// One `[[settings]]` entry of a manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingSpec {
    /// A top-level key of the config stanza `host-config.read` returns,
    /// or for a secret, the key `host-secrets.read` takes.
    pub key: String,
    /// Shown beside the field. Sentence case.
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub kind: SettingKind,
    /// Whether the plugin can't work without a value. The host still loads
    /// it without one; an administrator just can't clear the last source.
    #[serde(default)]
    pub required: bool,
    /// The values a [`SettingKind::Choice`] allows, and only for that kind.
    #[serde(default)]
    pub choices: Option<Vec<String>>,
    /// Handed to the guest when neither an administrator nor config.toml
    /// sets the key. Must match `kind`; never allowed for a secret.
    #[serde(default)]
    pub default: Option<toml::Value>,
}

/// What a plugin setting holds, which picks its form field and how a value
/// is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
#[graphql(name = "PluginSettingKind")]
pub enum SettingKind {
    Text,
    /// An absolute `http` or `https` URL.
    Url,
    /// Read through `host-secrets.read`, never `host-config.read`, and
    /// never readable back.
    Secret,
    Boolean,
    /// A signed 64-bit integer.
    Integer,
    /// One of the setting's `choices`.
    Choice,
}

impl SettingSpec {
    /// Check `raw` against this setting's kind and return the value the
    /// guest gets: a TOML boolean or integer for those kinds, else a string.
    ///
    /// # Errors
    ///
    /// A client-safe reason when `raw` isn't a value of the kind.
    pub fn parse_value(&self, raw: &str) -> Result<toml::Value, String> {
        match self.kind {
            SettingKind::Text | SettingKind::Secret => Ok(toml::Value::String(raw.to_string())),
            SettingKind::Url => {
                let is_web = url::Url::parse(raw.trim()).is_ok_and(|url| {
                    matches!(url.scheme(), "http" | "https") && url.host().is_some()
                });
                if !is_web {
                    return Err("must be an http or https URL".into());
                }
                Ok(toml::Value::String(raw.trim().to_string()))
            }
            SettingKind::Boolean => match raw {
                "true" => Ok(toml::Value::Boolean(true)),
                "false" => Ok(toml::Value::Boolean(false)),
                _ => Err("must be true or false".into()),
            },
            SettingKind::Integer => raw
                .trim()
                .parse::<i64>()
                .map(toml::Value::Integer)
                .map_err(|_| "must be a whole number".into()),
            SettingKind::Choice => {
                let choices = self.choices.as_deref().unwrap_or_default();
                if choices.iter().any(|c| c == raw) {
                    Ok(toml::Value::String(raw.to_string()))
                } else {
                    Err(format!("must be one of {}", choices.join(", ")))
                }
            }
        }
    }

    /// The manifest `default` in the string form clients and storage use.
    pub fn default_string(&self) -> Option<String> {
        self.default.as_ref().map(setting_string)
    }

    fn check(&self, manifest: &PluginManifest) -> Result<(), String> {
        let key = &self.key;
        if key.is_empty() || key.len() > crate::dispatch::MAX_SECRET_KEY_BYTES {
            return Err("a setting's key is empty or too long".into());
        }
        if self.label.trim().is_empty() {
            return Err(format!("setting `{key}` has no label"));
        }
        match (self.kind, &self.choices) {
            (SettingKind::Choice, Some(choices)) if !choices.is_empty() => {}
            (SettingKind::Choice, _) => {
                return Err(format!("choice setting `{key}` lists no choices"));
            }
            (_, Some(_)) => return Err(format!("setting `{key}` has choices but isn't a choice")),
            (_, None) => {}
        }
        if self.kind == SettingKind::Secret {
            if self.default.is_some() {
                return Err(format!("secret setting `{key}` has a default"));
            }
            if !manifest.secrets_read.iter().any(|k| k == key) {
                return Err(format!(
                    "secret setting `{key}` isn't declared in secrets_read"
                ));
            }
        }
        if let Some(default) = &self.default {
            let matches = match (self.kind, default) {
                (SettingKind::Boolean, toml::Value::Boolean(_))
                | (SettingKind::Integer, toml::Value::Integer(_)) => true,
                (
                    SettingKind::Text | SettingKind::Url | SettingKind::Choice,
                    toml::Value::String(s),
                ) => self.parse_value(s).is_ok(),
                _ => false,
            };
            if !matches {
                return Err(format!(
                    "setting `{key}` has a default that doesn't fit its kind"
                ));
            }
        }
        Ok(())
    }
}

/// A setting's value as clients see it and storage keeps it: a string as
/// itself, anything else in TOML syntax (`true`, `42`).
pub(crate) fn setting_string(value: &toml::Value) -> String {
    match value {
        toml::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The `[embedding]` table of an embedder plugin's manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbeddingClaim {
    /// Vector namespace stored alongside every embedding; queries embed
    /// into the same namespace. kebab-case by convention
    /// (e.g. `"potion-base-8m"`).
    pub namespace: String,
    /// Free-form model identifier persisted with each vector
    /// (e.g. `"minishlab/potion-base-8M"`).
    pub model_id: String,
    /// Dimensionality every returned vector must have.
    pub dimensions: u32,
    /// The plugin can run a model an administrator chose, handed to it as
    /// `[embedding_model]` in its config; the rest of this table describes its
    /// built-in model. See [`crate::local_model`].
    #[serde(default)]
    pub custom_models: bool,
    /// What the vectors are compared with. Each purpose has its own embedder,
    /// so a photo-search model never takes over the works index.
    #[serde(default)]
    pub purpose: EmbeddingPurpose,
}

/// What an embedder's vectors are for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EmbeddingPurpose {
    /// Text compared with text: the works index and its queries.
    #[default]
    Works,
    /// Queries compared with pictures: the text tower of the image model
    /// Photos analyses with, whose `namespace` is that model's.
    Photos,
    /// Queries and tag prompts compared with sound: the text tower of the
    /// audio model music's sonic analysis runs, whose `namespace` is that
    /// model's.
    Music,
}

/// The `[inference]` table: what a plugin's models need of the hardware that
/// runs them. Without it they run wherever their workload is set to.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct InferenceNeeds {
    /// Its models run only on a GPU; without one they don't run.
    #[serde(default)]
    pub gpu_only: bool,
    /// They won't run with less than this many GiB free where they'd run: a
    /// discrete GPU's VRAM, or the system's RAM.
    #[serde(default)]
    pub min_memory_gb: Option<u32>,
}

impl InferenceNeeds {
    pub fn needs(&self) -> noflex_inference::Needs {
        noflex_inference::Needs {
            gpu_only: self.gpu_only,
            min_memory: u64::from(self.min_memory_gb.unwrap_or(0)) * noflex_inference::GIB,
            full_precision: false,
            one_at_a_time: false,
        }
    }
}

/// One `[[tasks]]` entry: a named piece of periodic background work.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRegistration {
    /// Guest-defined task name, handed verbatim to `run-task`.
    pub name: String,
    /// How often the host invokes the task. Sub-second intervals are
    /// allowed; the floor is the runtime's scheduling granularity.
    pub interval_ms: u64,
    /// Optional static payload passed to every scheduled invocation
    /// (JSON by convention). Dynamic payloads come from
    /// `host-tasks.enqueue`.
    #[serde(default)]
    pub payload: Option<String>,
    /// Each tick runs the task once for every user who has linked an
    /// account through the plugin and has no chain running, bound to them
    /// and with their id as the payload, in place of the unbound run.
    /// Requires the `user-link` hook, and no static `payload`.
    #[serde(default)]
    pub per_user: bool,
}

/// True when `capabilities` declares `background` — the shared gate for
/// manifest `[[tasks]]` registration, the guest's `host-tasks.enqueue`
/// import, and host-side task enqueue.
pub(crate) fn declares_background(capabilities: &[String]) -> bool {
    capabilities.iter().any(|c| c == "background")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PriorityKey {
    pub hook: HookKind,
    pub work_kind: Option<WorkKindFilter>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Enum)]
pub enum HookKind {
    Metadata,
    Image,
    Subtitle,
    /// Remote recap, intro and credits markers.
    Segments,
    /// A track's lyrics from an online catalogue.
    Lyrics,
    /// Titles outside the library.
    Discovery,
    /// Services that fetch what viewers request.
    Acquisition,
    EventConsumer,
    UserLink,
    Auth,
    Embedder,
    Ratings,
    MapTiles,
    /// Reading a description of what to play into a plan.
    MusicPlanner,
    HttpRoutes,
    /// An API for apps outside NoFlex at the server's root.
    ApiMount,
    ProviderOperations,
    /// Background media analysis with a scoped source.
    AnalysisProvider,
    Background,
}

impl HookKind {
    pub const ALL: &'static [HookKind] = &[
        HookKind::Metadata,
        HookKind::Image,
        HookKind::Subtitle,
        HookKind::Segments,
        HookKind::Lyrics,
        HookKind::Discovery,
        HookKind::Acquisition,
        HookKind::EventConsumer,
        HookKind::UserLink,
        HookKind::Auth,
        HookKind::Embedder,
        HookKind::Ratings,
        HookKind::MapTiles,
        HookKind::MusicPlanner,
        HookKind::HttpRoutes,
        HookKind::ApiMount,
        HookKind::ProviderOperations,
        HookKind::AnalysisProvider,
        HookKind::Background,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            HookKind::Metadata => "metadata",
            HookKind::Image => "image",
            HookKind::Subtitle => "subtitle",
            HookKind::Segments => "segments",
            HookKind::Lyrics => "lyrics",
            HookKind::Discovery => "discovery",
            HookKind::Acquisition => "acquisition",
            HookKind::EventConsumer => "event-consumer",
            HookKind::UserLink => "user-link",
            HookKind::Auth => "external-auth",
            HookKind::Embedder => "embedder",
            HookKind::Ratings => "ratings",
            HookKind::MapTiles => "map-tiles",
            HookKind::MusicPlanner => "music-planner",
            HookKind::HttpRoutes => "http-routes",
            HookKind::ApiMount => "api-mount",
            HookKind::ProviderOperations => "provider-operations",
            HookKind::AnalysisProvider => "analysis-provider",
            HookKind::Background => "background",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "metadata" => Some(HookKind::Metadata),
            "image" => Some(HookKind::Image),
            "subtitle" => Some(HookKind::Subtitle),
            "segments" => Some(HookKind::Segments),
            "lyrics" => Some(HookKind::Lyrics),
            "discovery" => Some(HookKind::Discovery),
            "acquisition" => Some(HookKind::Acquisition),
            "event-consumer" => Some(HookKind::EventConsumer),
            "user-link" | "user_link" => Some(HookKind::UserLink),
            "external-auth" | "external_auth" => Some(HookKind::Auth),
            "embedder" => Some(HookKind::Embedder),
            "ratings" => Some(HookKind::Ratings),
            "map-tiles" | "map_tiles" => Some(HookKind::MapTiles),
            "music-planner" | "music_planner" => Some(HookKind::MusicPlanner),
            "http-routes" => Some(HookKind::HttpRoutes),
            "api-mount" => Some(HookKind::ApiMount),
            "provider-operations" => Some(HookKind::ProviderOperations),
            "analysis-provider" => Some(HookKind::AnalysisProvider),
            "background" => Some(HookKind::Background),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Enum)]
pub enum WorkKindFilter {
    Movie,
    Series,
    Season,
    Episode,
    Album,
    Track,
    Artist,
    AudioBook,
    Photo,
    Book,
}

impl WorkKindFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkKindFilter::Movie => "movie",
            WorkKindFilter::Series => "series",
            WorkKindFilter::Season => "season",
            WorkKindFilter::Episode => "episode",
            WorkKindFilter::Album => "album",
            WorkKindFilter::Track => "track",
            WorkKindFilter::Artist => "artist",
            WorkKindFilter::AudioBook => "audio-book",
            WorkKindFilter::Photo => "photo",
            WorkKindFilter::Book => "book",
        }
    }
}

impl std::fmt::Display for WorkKindFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error)]
pub enum ManifestParseError {
    #[error("toml: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("utf-8: {0}")]
    Utf8(#[from] std::str::Utf8Error),
    #[error("unknown api version `{0}` (expected MAJOR.MINOR like \"0.1\")")]
    BadApiVersion(String),
}

impl PluginManifest {
    /// Parse manifest TOML from a byte slice.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ManifestParseError> {
        let s = std::str::from_utf8(bytes)?;
        let m: PluginManifest = toml::from_str(s)?;
        Ok(m)
    }

    /// Returns (major, minor) for the declared `noflex_api_version`.
    pub fn api_major_minor(&self) -> Result<(u32, u32), ManifestParseError> {
        let mut it = self.noflex_api_version.split('.');
        let major = it
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(|| ManifestParseError::BadApiVersion(self.noflex_api_version.clone()))?;
        let minor = it
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(|| ManifestParseError::BadApiVersion(self.noflex_api_version.clone()))?;
        if it.next().is_some() {
            return Err(ManifestParseError::BadApiVersion(
                self.noflex_api_version.clone(),
            ));
        }
        Ok((major, minor))
    }

    /// Validate fields that define the host/guest boundary before compilation.
    pub fn check_contract(&self, path: &Path) -> Result<(), HostError> {
        let reject = |reason: String| HostError::Manifest {
            path: path.to_path_buf(),
            reason,
        };
        if self.manifest_version != MANIFEST_VERSION {
            return Err(reject(format!(
                "unsupported manifest_version {} (expected {MANIFEST_VERSION})",
                self.manifest_version
            )));
        }
        validate_plugin_id(&self.plugin_id).map_err(|reason| reject(reason.to_string()))?;
        for hook in &self.hooks {
            if HookKind::parse(hook).is_none() {
                return Err(reject(format!("unsupported hook `{hook}`")));
            }
        }
        for (hook, seconds) in &self.deadlines_secs {
            if HookKind::parse(hook).is_none() {
                return Err(reject(format!(
                    "deadline configured for unsupported hook `{hook}`"
                )));
            }
            if *seconds == 0 {
                return Err(reject(format!("invalid deadline for hook `{hook}`")));
            }
        }
        if self.memory_limit_mb == Some(0) {
            return Err(reject("memory_limit_mb must be greater than zero".into()));
        }
        self.check_capabilities(path)?;
        crate::providers::check_manifest(self).map_err(reject)?;
        crate::analysis::check_manifest(self).map_err(reject)?;
        if self.routes.is_empty() && self.hooks.iter().any(|hook| hook == "http-routes") {
            return Err(reject(
                "http-routes requires at least one [[routes]] entry".into(),
            ));
        }
        self.compile_routes(path)?;
        let mounts = self.hooks.iter().any(|hook| hook == "api-mount");
        match (&self.api_mount, mounts) {
            (Some(mount), true) => mount.check().map_err(reject)?,
            (None, true) => return Err(reject("api-mount requires an [api_mount] table".into())),
            (Some(_), false) => {
                return Err(reject(
                    "[api_mount] is allowed only with the api-mount hook".into(),
                ));
            }
            (None, false) => {}
        }
        self.check_vocabulary().map_err(reject)?;
        for (index, setting) in self.settings.iter().enumerate() {
            if self.settings[..index].iter().any(|s| s.key == setting.key) {
                return Err(reject(format!("duplicate setting `{}`", setting.key)));
            }
            setting.check(self).map_err(reject)?;
        }
        if self.setting(CONNECTIONS_KEY).is_some() {
            return Err(reject(format!(
                "setting key `{CONNECTIONS_KEY}` is reserved"
            )));
        }
        if let Some(connections) = &self.connections {
            if connections.label.trim().is_empty() {
                return Err(reject("[connections] has no label".into()));
            }
            if connections.max == 0 || connections.max > ConnectionsSpec::LIMIT {
                return Err(reject(format!(
                    "[connections] max must be between 1 and {}",
                    ConnectionsSpec::LIMIT
                )));
            }
            if connections.fields.is_empty() {
                return Err(reject("[connections] declares no fields".into()));
            }
            for (index, field) in connections.fields.iter().enumerate() {
                if matches!(field.key.as_str(), "id" | "name") || field.key.contains('/') {
                    return Err(reject(format!(
                        "connection field key `{}` is reserved",
                        field.key
                    )));
                }
                if connections.fields[..index]
                    .iter()
                    .any(|f| f.key == field.key)
                {
                    return Err(reject(format!(
                        "duplicate connection field `{}`",
                        field.key
                    )));
                }
                field.check(self).map_err(reject)?;
            }
        }
        Ok(())
    }

    /// Compile the manifest's route templates for this load.
    pub(crate) fn compile_routes(
        &self,
        path: &Path,
    ) -> Result<crate::http_routes::CompiledRoutes, HostError> {
        crate::http_routes::CompiledRoutes::compile(&self.plugin_id, &self.routes).map_err(
            |reason| HostError::Manifest {
                path: path.to_path_buf(),
                reason,
            },
        )
    }

    /// The `[[settings]]` entry for `key`, if the manifest declares one.
    pub fn setting(&self, key: &str) -> Option<&SettingSpec> {
        self.settings.iter().find(|s| s.key == key)
    }

    fn check_capabilities(&self, path: &Path) -> Result<(), HostError> {
        let reject = |reason: String| HostError::Manifest {
            path: path.to_path_buf(),
            reason,
        };
        for (index, capability) in self.capabilities.iter().enumerate() {
            if !CAPABILITIES.contains(&capability.as_str()) {
                return Err(reject(format!("unsupported capability `{capability}`")));
            }
            if self.capabilities[..index].contains(capability) {
                return Err(reject(format!("duplicate capability `{capability}`")));
            }
        }
        let has = |capability: &str| self.capabilities.iter().any(|item| item == capability);
        if !self.http_egress_hosts.is_empty() && !has("http.egress") {
            return Err(reject(
                "http_egress_hosts declared without the `http.egress` capability".into(),
            ));
        }
        if has("http.private-network") && !has("http.egress") {
            return Err(reject(
                "`http.private-network` requires the `http.egress` capability".into(),
            ));
        }
        for (keys, capability, field) in [
            (&self.secrets_read, "secrets.read", "secrets_read"),
            (
                &self.user_secrets_read,
                "user-secrets.read",
                "user_secrets_read",
            ),
            (
                &self.user_secrets_write,
                "user-secrets.write",
                "user_secrets_write",
            ),
        ] {
            if !keys.is_empty() && !has(capability) {
                return Err(reject(format!(
                    "{field} declared without the `{capability}` capability"
                )));
            }
            for key in keys {
                if key.is_empty() || key.len() > crate::dispatch::MAX_SECRET_KEY_BYTES {
                    return Err(reject(format!("invalid secret key in {field}")));
                }
            }
        }
        match (has("library.tags.write"), self.tag_namespaces.is_empty()) {
            (false, false) => {
                return Err(reject(
                    "tag_namespaces declared without the `library.tags.write` capability".into(),
                ));
            }
            (true, true) => {
                return Err(reject(
                    "`library.tags.write` declared without any tag_namespaces".into(),
                ));
            }
            _ => {}
        }
        for (index, namespace) in self.tag_namespaces.iter().enumerate() {
            if !valid_namespace(namespace) {
                return Err(reject(format!(
                    "tag namespace `{namespace}` must be lowercase letters, digits and `-`"
                )));
            }
            if noflex_storage::domain::CORE_TAG_NAMESPACES.contains(&namespace.as_str()) {
                return Err(reject(format!(
                    "tag namespace `{namespace}` belongs to the server"
                )));
            }
            if self.tag_namespaces[..index].contains(namespace) {
                return Err(reject(format!("duplicate tag namespace `{namespace}`")));
            }
        }
        Ok(())
    }

    /// The first of this plugin's tag namespaces one of `others` claims,
    /// with that plugin's id. A manifest with this plugin's own id doesn't
    /// count, as loading it replaces that version.
    pub(crate) fn contested_namespace<'a>(
        &self,
        others: impl IntoIterator<Item = &'a PluginManifest>,
    ) -> Option<(String, String)> {
        others
            .into_iter()
            .filter(|other| other.plugin_id != self.plugin_id)
            .find_map(|other| {
                self.tag_namespaces
                    .iter()
                    .find(|namespace| other.tag_namespaces.contains(namespace))
                    .map(|namespace| (namespace.clone(), other.plugin_id.clone()))
            })
    }

    /// Validate the `[[tasks]]` registrations: non-empty unique names,
    /// non-zero intervals, and the `background` capability declared. Task
    /// registration is declarative precisely so capability review stays
    /// static, so an undeclared task schedule is a load-time rejection.
    pub fn check_tasks(&self, path: &Path) -> Result<(), HostError> {
        let reject = |reason: String| HostError::Manifest {
            path: path.to_path_buf(),
            reason,
        };
        if self.tasks.is_empty() {
            return Ok(());
        }
        if !declares_background(&self.capabilities) {
            return Err(reject(
                "[[tasks]] registered without the `background` capability".into(),
            ));
        }
        for (i, task) in self.tasks.iter().enumerate() {
            if task.name.is_empty() {
                return Err(reject(format!("tasks[{i}] has an empty name")));
            }
            if task.interval_ms == 0 {
                return Err(reject(format!("task `{}` has interval_ms = 0", task.name)));
            }
            if task
                .payload
                .as_ref()
                .is_some_and(|payload| payload.len() > crate::dispatch::MAX_TASK_PAYLOAD_BYTES)
            {
                return Err(reject(format!("task `{}` payload is too large", task.name)));
            }
            if self.tasks[..i].iter().any(|t| t.name == task.name) {
                return Err(reject(format!("duplicate task name `{}`", task.name)));
            }
            let links = self
                .hooks
                .iter()
                .any(|h| HookKind::parse(h) == Some(HookKind::UserLink));
            if task.per_user && !links {
                return Err(reject(format!(
                    "per-user task `{}` declared without the user-link hook",
                    task.name
                )));
            }
            if task.per_user && task.payload.is_some() {
                return Err(reject(format!(
                    "per-user task `{}` has a payload; its runs carry the user's id",
                    task.name
                )));
            }
        }
        Ok(())
    }

    /// Validate `enrich`, which only a metadata provider can serve.
    pub fn check_enrich(&self, path: &Path) -> Result<(), HostError> {
        if self.enrich
            && !self
                .hooks
                .iter()
                .any(|h| HookKind::parse(h) == Some(HookKind::Metadata))
        {
            return Err(HostError::Manifest {
                path: path.to_path_buf(),
                reason: "enrich declared without the metadata hook".into(),
            });
        }
        Ok(())
    }

    /// Validate the `[embedding]` claim against the declared hooks: the
    /// `embedder` hook requires the table (the host cannot namespace or
    /// dimension-check vectors without it), and a table without the hook
    /// is a manifest bug worth rejecting at load.
    pub fn check_embedding(&self, path: &Path) -> Result<(), HostError> {
        if self
            .inference
            .min_memory_gb
            .is_some_and(|gb| gb == 0 || gb > 1024)
        {
            return Err(HostError::Manifest {
                path: path.to_path_buf(),
                reason: "[inference] min_memory_gb must be between 1 and 1024".into(),
            });
        }
        let reject = |reason: String| HostError::Manifest {
            path: path.to_path_buf(),
            reason,
        };
        let declares_embedder = self
            .hooks
            .iter()
            .any(|h| HookKind::parse(h) == Some(HookKind::Embedder));
        match (&self.embedding, declares_embedder) {
            (Some(claim), true) => {
                if claim.namespace.is_empty() {
                    return Err(reject("[embedding] namespace is empty".into()));
                }
                if claim.model_id.is_empty() {
                    return Err(reject("[embedding] model_id is empty".into()));
                }
                if claim.dimensions == 0 {
                    return Err(reject("[embedding] dimensions = 0".into()));
                }
                Ok(())
            }
            (None, true) => Err(reject(
                "embedder hook declared without an [embedding] table".into(),
            )),
            (Some(_), false) => Err(reject(
                "[embedding] table declared without the embedder hook".into(),
            )),
            (None, false) => Ok(()),
        }
    }

    /// Validate event hooks, capabilities, topic ownership and exact schema versions.
    pub fn check_events(&self, path: &Path) -> Result<(), HostError> {
        use crate::events::{BUILTIN_VERSION, MAX_DECLARATIONS, TOPICS, custom_namespace};

        let reject = |reason: String| HostError::Manifest {
            path: path.to_path_buf(),
            reason,
        };
        if self.has_event_subscriptions()
            && !self
                .hooks
                .iter()
                .any(|h| HookKind::parse(h) == Some(HookKind::EventConsumer))
        {
            return Err(reject(
                "events declared without the event-consumer hook".into(),
            ));
        }
        if self.event_batching && !self.has_event_subscriptions() {
            return Err(reject("event_batching requires event subscriptions".into()));
        }
        for event in &self.events {
            if !TOPICS.contains(&event.as_str()) {
                return Err(reject(format!(
                    "unknown event `{event}` (expected one of: {})",
                    TOPICS.join(", ")
                )));
            }
        }
        if self.event_subscriptions.len() > MAX_DECLARATIONS
            || self.event_publications.len() > MAX_DECLARATIONS
        {
            return Err(reject("too many event declarations".into()));
        }
        let has = |cap| crate::dispatch::has_capability(&self.capabilities, cap);
        for (i, sub) in self.event_subscriptions.iter().enumerate() {
            let builtin = TOPICS.contains(&sub.topic.as_str());
            let valid_topic = if builtin {
                sub.version == BUILTIN_VERSION && !self.subscribed_to(&sub.topic)
            } else {
                has("events.subscribe")
                    && custom_namespace(&sub.topic).is_some()
                    && sub.version != 0
            };
            if !valid_topic
                || !sub.validate()
                || self.event_subscriptions[..i]
                    .iter()
                    .any(|s| s.matches_topic(&sub.topic, sub.version))
            {
                return Err(reject(format!("invalid event_subscriptions[{i}]")));
            }
        }
        for (i, publication) in self.event_publications.iter().enumerate() {
            if !has("events.publish")
                || custom_namespace(&publication.topic) != Some(self.plugin_id.as_str())
                || publication.version == 0
                || !publication.valid_audience()
                || self.event_publications[..i].iter().any(|prior| {
                    prior.topic == publication.topic && prior.version == publication.version
                })
            {
                return Err(reject(format!("invalid event_publications[{i}]")));
            }
        }
        if !self.event_publications.is_empty() && !self.tasks.iter().any(|task| !task.per_user) {
            return Err(reject(
                "event_publications require an unbound manifest task".into(),
            ));
        }
        Ok(())
    }

    /// Whether the plugin needs a transient event mailbox.
    pub(crate) fn has_event_subscriptions(&self) -> bool {
        !self.events.is_empty() || !self.event_subscriptions.is_empty()
    }

    /// Match the default, unfiltered version-1 manifest shorthand.
    pub fn subscribed_to(&self, topic: &str) -> bool {
        self.events.iter().any(|event| event == topic)
    }

    /// Whether the requested topic/version is declared and the custom capability is present.
    pub(crate) fn receives_event(&self, topic: &str, version: u32) -> bool {
        if crate::events::custom_namespace(topic).is_some()
            && !crate::dispatch::has_capability(&self.capabilities, "events.subscribe")
        {
            return false;
        }
        (version == crate::events::BUILTIN_VERSION && self.subscribed_to(topic))
            || self
                .event_subscriptions
                .iter()
                .any(|s| s.matches_topic(topic, version))
    }

    /// Validate that this manifest names the host's exact plugin API version.
    /// Mixed host/guest versions are unsupported because generated component
    /// bindings move together even when a change looks additive.
    fn check_vocabulary(&self) -> Result<(), String> {
        for (index, entry) in self.id_namespaces.iter().enumerate() {
            let namespace = &entry.namespace;
            if !noflex_core::external_id::is_namespace(namespace) {
                return Err(format!(
                    "id namespace `{namespace}` isn't lowercase letters, digits and hyphens"
                ));
            }
            if self.id_namespaces[..index]
                .iter()
                .any(|n| &n.namespace == namespace)
            {
                return Err(format!("id namespace `{namespace}` is described twice"));
            }
            let described = &entry.described;
            if described.label.trim().is_empty() || described.label.len() > 64 {
                return Err(format!("id namespace `{namespace}` needs a short label"));
            }
            for template in described.link.iter().chain(described.links.values()) {
                if !noflex_core::IdNamespace::is_link_template(template) {
                    return Err(format!(
                        "id namespace `{namespace}` links somewhere other than an http(s) URL with one {{value}}"
                    ));
                }
            }
        }
        for (index, entry) in self.rating_sources.iter().enumerate() {
            let source = &entry.source;
            if !noflex_core::providers::is_source_slug(source) {
                return Err(format!("rating source `{source}` isn't a slug"));
            }
            if self.rating_sources[..index]
                .iter()
                .any(|r| &r.source == source)
            {
                return Err(format!("rating source `{source}` is described twice"));
            }
            if entry.shown.label.trim().is_empty() || entry.shown.label.len() > 64 {
                return Err(format!("rating source `{source}` needs a short label"));
            }
        }
        Ok(())
    }

    pub fn check_api_compat(&self, path: &Path) -> Result<(), HostError> {
        self.api_major_minor().map_err(|e| HostError::Manifest {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })?;
        let expected = format!(
            "{}.{}",
            noflex_plugin_wit::API_MAJOR,
            noflex_plugin_wit::API_MINOR
        );
        if self.noflex_api_version != expected {
            return Err(HostError::ApiVersionMismatch {
                expected,
                plugin_api: self.noflex_api_version.clone(),
            });
        }
        Ok(())
    }
}

fn valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace.len() <= MAX_NAMESPACE_BYTES
        && namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(crate) fn validate_plugin_id(id: &str) -> Result<(), &'static str> {
    let mut components = Path::new(id).components();
    if id.is_empty()
        || components.next() != Some(Component::Normal(std::ffi::OsStr::new(id)))
        || components.next().is_some()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err("plugin_id must be a non-empty safe ASCII path component");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_minimal_manifest() {
        let toml = r#"
            manifest_version = 1
            plugin_id = "tmdb"
            display_name = "TMDb"
            version = "0.1.0"
            noflex_api_version = "0.1"
            hooks = ["metadata", "image"]
        "#;
        let m = PluginManifest::from_bytes(toml.as_bytes()).expect("parses");
        assert_eq!(m.plugin_id, "tmdb");
        assert_eq!(m.hooks, vec!["metadata".to_string(), "image".to_string()]);
        assert_eq!(m.api_major_minor().unwrap(), (0, 1));
    }

    #[test]
    fn rejects_bad_api_version() {
        let toml = r#"
            manifest_version = 1
            plugin_id = "tmdb"
            display_name = "TMDb"
            version = "0.1.0"
            noflex_api_version = "not-a-version"
            hooks = []
        "#;
        let m = PluginManifest::from_bytes(toml.as_bytes()).expect("toml parses");
        assert!(matches!(
            m.api_major_minor(),
            Err(ManifestParseError::BadApiVersion(_))
        ));
    }

    #[test]
    fn hook_round_trip() {
        for h in HookKind::ALL {
            assert_eq!(HookKind::parse(h.as_str()), Some(*h));
        }
    }

    #[test]
    fn plugin_ids_are_safe_single_components() {
        for valid in ["tmdb", "media-db.v2", "provider_1"] {
            assert_eq!(validate_plugin_id(valid), Ok(()));
        }
        for invalid in ["", ".", "..", "../escape", "a/b", "a\\b", "💥"] {
            assert!(validate_plugin_id(invalid).is_err(), "accepted {invalid:?}");
        }
    }

    #[test]
    fn contract_rejects_schema_and_unknown_hooks() {
        let parse = |version, hooks| {
            PluginManifest::from_bytes(
                format!(
                    "manifest_version = {version}\nplugin_id = \"p\"\ndisplay_name = \"P\"\n\
                     version = \"1\"\nnoflex_api_version = \"{}.{}\"\nhooks = [{hooks}]",
                    noflex_plugin_wit::API_MAJOR,
                    noflex_plugin_wit::API_MINOR,
                )
                .as_bytes(),
            )
            .unwrap()
        };
        assert!(
            parse(2, "\"metadata\"")
                .check_contract(Path::new("p.wasm"))
                .is_err()
        );
        assert!(
            parse(1, "\"future-hook\"")
                .check_contract(Path::new("p.wasm"))
                .is_err()
        );
        parse(1, "\"subtitle\"")
            .check_contract(Path::new("p.wasm"))
            .expect("subtitle is a supported hook");
        // The pre-0.8 `auth` spelling is gone; only `external-auth` names
        // the hook.
        assert!(
            parse(1, "\"auth\"")
                .check_contract(Path::new("p.wasm"))
                .is_err()
        );
        parse(1, "\"external-auth\"")
            .check_contract(Path::new("p.wasm"))
            .expect("external-auth is a supported hook");
    }

    #[test]
    fn api_version_is_exact() {
        let expected = format!(
            "{}.{}",
            noflex_plugin_wit::API_MAJOR,
            noflex_plugin_wit::API_MINOR
        );
        let base = |api: &str| {
            PluginManifest::from_bytes(
                format!(
                    "manifest_version = 1\nplugin_id = \"p\"\ndisplay_name = \"P\"\n\
                     version = \"1\"\nnoflex_api_version = \"{api}\"\nhooks = [\"metadata\"]"
                )
                .as_bytes(),
            )
            .unwrap()
        };
        base(&expected)
            .check_api_compat(Path::new("p.wasm"))
            .unwrap();
        assert!(
            base(&format!("{expected}.0"))
                .check_api_compat(Path::new("p.wasm"))
                .is_err()
        );
    }

    #[test]
    fn parses_tasks() {
        let toml = r#"
            manifest_version = 1
            plugin_id = "sweeper"
            display_name = "Sweeper"
            version = "0.1.0"
            noflex_api_version = "0.1"
            hooks = ["background"]
            capabilities = ["background"]

            [[tasks]]
            name = "sweep"
            interval_ms = 50

            [[tasks]]
            name = "nightly"
            interval_ms = 86_400_000
            payload = "{\"mode\":\"full\"}"
        "#;
        let m = PluginManifest::from_bytes(toml.as_bytes()).expect("parses");
        assert_eq!(m.tasks.len(), 2);
        assert_eq!(m.tasks[0].name, "sweep");
        assert_eq!(m.tasks[0].interval_ms, 50);
        assert_eq!(m.tasks[0].payload, None);
        assert_eq!(m.tasks[1].payload.as_deref(), Some("{\"mode\":\"full\"}"));
        m.check_tasks(Path::new("sweeper.wasm")).expect("valid");
    }

    #[test]
    fn secret_allowlists_require_matching_capabilities() {
        let manifest = PluginManifest::from_bytes(
            br#"
                manifest_version = 1
                plugin_id = "p"
                display_name = "P"
                version = "0.1.0"
                noflex_api_version = "0.1"
                secrets_read = ["token"]
            "#,
        )
        .unwrap();
        assert!(manifest.check_contract(Path::new("p.wasm")).is_err());

        let manifest = PluginManifest::from_bytes(
            br#"
                manifest_version = 1
                plugin_id = "p"
                display_name = "P"
                version = "0.1.0"
                noflex_api_version = "0.1"
                capabilities = ["user-secrets.write"]
                user_secrets_write = ["token"]
            "#,
        )
        .unwrap();
        manifest.check_contract(Path::new("p.wasm")).unwrap();
    }

    #[test]
    fn tasks_require_background_capability() {
        let toml = r#"
            manifest_version = 1
            plugin_id = "sweeper"
            display_name = "Sweeper"
            version = "0.1.0"
            noflex_api_version = "0.1"

            [[tasks]]
            name = "sweep"
            interval_ms = 1000
        "#;
        let m = PluginManifest::from_bytes(toml.as_bytes()).expect("parses");
        assert!(m.check_tasks(Path::new("sweeper.wasm")).is_err());
    }

    #[test]
    fn embedding_claim_pairs_with_embedder_hook() {
        let toml = r#"
            manifest_version = 1
            plugin_id = "potion"
            display_name = "Potion"
            version = "0.1.0"
            noflex_api_version = "0.1"
            hooks = ["embedder"]
            capabilities = ["assets.read"]

            [embedding]
            namespace = "potion-base-8m"
            model_id = "minishlab/potion-base-8M"
            dimensions = 256
        "#;
        let m = PluginManifest::from_bytes(toml.as_bytes()).expect("parses");
        m.check_embedding(Path::new("potion.wasm")).expect("valid");
    }

    #[test]
    fn embedding_requires_hook_and_table() {
        let base = |extra: &str| {
            format!(
                "manifest_version = 1\nplugin_id = \"p\"\ndisplay_name = \"P\"\n\
                 version = \"0.1.0\"\nnoflex_api_version = \"0.4\"\n{extra}"
            )
        };
        let no_table =
            PluginManifest::from_bytes(base("hooks = [\"embedder\"]").as_bytes()).expect("parses");
        assert!(no_table.check_embedding(Path::new("p.wasm")).is_err());

        let no_hook = PluginManifest::from_bytes(
            base("hooks = []\n[embedding]\nnamespace = \"n\"\nmodel_id = \"m\"\ndimensions = 8")
                .as_bytes(),
        )
        .expect("parses");
        assert!(no_hook.check_embedding(Path::new("p.wasm")).is_err());

        let zero_dims = PluginManifest::from_bytes(
            base(
                "hooks = [\"embedder\"]\n[embedding]\nnamespace = \"n\"\nmodel_id = \"m\"\ndimensions = 0",
            )
            .as_bytes(),
        )
        .expect("parses");
        assert!(zero_dims.check_embedding(Path::new("p.wasm")).is_err());
    }

    #[test]
    fn events_default_to_nothing() {
        let toml = r#"
            manifest_version = 1
            plugin_id = "gotify"
            display_name = "Gotify"
            version = "0.1.0"
            noflex_api_version = "0.1"
            hooks = ["event-consumer"]
        "#;
        let m = PluginManifest::from_bytes(toml.as_bytes()).expect("parses");
        m.check_events(Path::new("gotify.wasm")).expect("valid");
        assert!(!m.subscribed_to("work-played"));
        assert!(!m.subscribed_to("scrobble"));
        assert!(!m.event_batching);

        let m = PluginManifest::from_bytes(format!("{toml}\nevent_batching = true").as_bytes())
            .expect("parses");
        assert!(m.check_events(Path::new("gotify.wasm")).is_err());
    }

    #[test]
    fn enrich_needs_the_metadata_hook() {
        let toml = r#"
            manifest_version = 1
            plugin_id = "series"
            display_name = "Series"
            version = "0.1.0"
            noflex_api_version = "0.1"
            enrich = true
        "#;
        let with = |hooks: &str| {
            PluginManifest::from_bytes(format!("{toml}\nhooks = [{hooks}]").as_bytes())
                .expect("parses")
                .check_enrich(Path::new("series.wasm"))
        };
        with(r#""metadata""#).expect("a metadata provider may enrich");
        assert!(with(r#""image""#).is_err());
    }

    #[test]
    fn events_filter_subscriptions() {
        let toml = r#"
            manifest_version = 1
            plugin_id = "gotify"
            display_name = "Gotify"
            version = "0.1.0"
            noflex_api_version = "0.1"
            hooks = ["event-consumer"]
            events = ["playback-started", "scan-completed"]
            event_batching = true
        "#;
        let m = PluginManifest::from_bytes(toml.as_bytes()).expect("parses");
        m.check_events(Path::new("gotify.wasm")).expect("valid");
        assert!(m.event_batching);
        assert!(m.subscribed_to("playback-started"));
        assert!(m.subscribed_to("scan-completed"));
        assert!(!m.subscribed_to("work-played"));
        assert!(!m.subscribed_to("scrobble"));
    }

    #[test]
    fn events_require_supported_topics_and_consumer_hook() {
        let base = |extra: &str| {
            format!(
                "manifest_version = 1\nplugin_id = \"p\"\ndisplay_name = \"P\"\n\
                 version = \"0.1.0\"\nnoflex_api_version = \"0.1\"\n{extra}"
            )
        };
        for topic in ["work-deleted", "user-state-imported", "*"] {
            let unknown = PluginManifest::from_bytes(
                base(&format!(
                    "hooks = [\"event-consumer\"]\nevents = [\"{topic}\"]"
                ))
                .as_bytes(),
            )
            .expect("parses");
            let err = unknown
                .check_events(Path::new("p.wasm"))
                .expect_err("unsupported topic");
            assert!(err.to_string().contains(topic));
        }

        let no_hook = PluginManifest::from_bytes(base("events = [\"work-added\"]").as_bytes())
            .expect("parses");
        assert!(no_hook.check_events(Path::new("p.wasm")).is_err());
    }

    #[test]
    fn settings_are_checked_against_their_kind() {
        let check = |settings: &str| {
            PluginManifest::from_bytes(
                format!(
                    "manifest_version = 1\nplugin_id = \"p\"\ndisplay_name = \"P\"\n\
                     version = \"0.1.0\"\nnoflex_api_version = \"0.1\"\n\
                     capabilities = [\"secrets.read\"]\nsecrets_read = [\"token\"]\n{settings}"
                )
                .as_bytes(),
            )
            .unwrap()
            .check_contract(Path::new("p.wasm"))
        };
        check(
            r#"
            [[settings]]
            key = "url"
            label = "Endpoint"
            kind = "url"
            required = true
            default = "https://example.com/hook"
            [[settings]]
            key = "mode"
            label = "Mode"
            kind = "choice"
            choices = ["fast", "slow"]
            default = "fast"
            [[settings]]
            key = "retries"
            label = "Retries"
            kind = "integer"
            default = 3
            [[settings]]
            key = "token"
            label = "Token"
            kind = "secret"
            "#,
        )
        .expect("a valid schema");

        for (why, settings) in [
            (
                "duplicate key",
                "[[settings]]\nkey = \"a\"\nlabel = \"A\"\nkind = \"text\"\n\
                 [[settings]]\nkey = \"a\"\nlabel = \"A\"\nkind = \"boolean\"",
            ),
            (
                "choice without choices",
                "[[settings]]\nkey = \"a\"\nlabel = \"A\"\nkind = \"choice\"",
            ),
            (
                "choices on text",
                "[[settings]]\nkey = \"a\"\nlabel = \"A\"\nkind = \"text\"\nchoices = [\"x\"]",
            ),
            (
                "default outside the choices",
                "[[settings]]\nkey = \"a\"\nlabel = \"A\"\nkind = \"choice\"\n\
                 choices = [\"x\"]\ndefault = \"y\"",
            ),
            (
                "string default for an integer",
                "[[settings]]\nkey = \"a\"\nlabel = \"A\"\nkind = \"integer\"\ndefault = \"3\"",
            ),
            (
                "secret with a default",
                "[[settings]]\nkey = \"token\"\nlabel = \"T\"\nkind = \"secret\"\ndefault = \"x\"",
            ),
            (
                "secret outside secrets_read",
                "[[settings]]\nkey = \"other\"\nlabel = \"T\"\nkind = \"secret\"",
            ),
        ] {
            assert!(check(settings).is_err(), "accepted {why}");
        }
    }

    #[test]
    fn setting_values_parse_by_kind() {
        let spec = |kind, choices: Option<Vec<String>>| SettingSpec {
            key: "k".into(),
            label: "K".into(),
            description: None,
            kind,
            required: false,
            choices,
            default: None,
        };
        let url = spec(SettingKind::Url, None);
        assert!(url.parse_value("https://ntfy.example.com/noflex").is_ok());
        for bad in ["ftp://example.com", "example.com", "file:///etc/passwd"] {
            assert!(url.parse_value(bad).is_err(), "accepted {bad}");
        }
        let integer = spec(SettingKind::Integer, None);
        assert_eq!(integer.parse_value("42"), Ok(toml::Value::Integer(42)));
        assert!(integer.parse_value("4.2").is_err());
        let boolean = spec(SettingKind::Boolean, None);
        assert_eq!(boolean.parse_value("true"), Ok(toml::Value::Boolean(true)));
        assert!(boolean.parse_value("yes").is_err());
        let choice = spec(SettingKind::Choice, Some(vec!["a".into(), "b".into()]));
        assert!(choice.parse_value("b").is_ok());
        assert!(choice.parse_value("c").is_err());
    }

    fn tagging(id: &str, namespaces: &str) -> PluginManifest {
        PluginManifest::from_bytes(
            format!(
                r#"
                manifest_version = 1
                plugin_id = "{id}"
                display_name = "Tagger"
                version = "0.1.0"
                noflex_api_version = "0.1"
                capabilities = ["library.tags.write"]
                tag_namespaces = [{namespaces}]
                "#
            )
            .as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn tag_namespaces_are_the_plugins_own() {
        let path = Path::new("tagger.wasm");
        assert!(
            tagging("tagger", r#""trakt-list""#)
                .check_contract(path)
                .is_ok()
        );
        for (namespaces, reason) in [
            (r#""genre""#, "belongs to the server"),
            (r#""category""#, "belongs to the server"),
            (r#""Lists""#, "lowercase"),
            (r#""a", "a""#, "duplicate"),
            ("", "without any tag_namespaces"),
        ] {
            let error = tagging("tagger", namespaces)
                .check_contract(path)
                .unwrap_err()
                .to_string();
            assert!(error.contains(reason), "{namespaces}: {error}");
        }
        let mut untagged = tagging("tagger", r#""lists""#);
        untagged.capabilities.clear();
        assert!(
            untagged
                .check_contract(path)
                .unwrap_err()
                .to_string()
                .contains("without the `library.tags.write` capability")
        );

        let mine = tagging("tagger", r#""lists", "moods-of-mine""#);
        let rival = tagging("rival", r#""moods-of-mine""#);
        assert_eq!(
            mine.contested_namespace([&rival]),
            Some(("moods-of-mine".into(), "rival".into()))
        );
        assert_eq!(
            mine.contested_namespace([&tagging("tagger", r#""lists""#)]),
            None,
            "a reload of the same plugin"
        );
    }

    #[test]
    fn per_user_tasks_need_account_links_and_no_payload() {
        let manifest = |hooks: &str, payload: &str| {
            PluginManifest::from_bytes(
                format!(
                    r#"
                    manifest_version = 1
                    plugin_id = "syncer"
                    display_name = "Syncer"
                    version = "0.1.0"
                    noflex_api_version = "0.1"
                    hooks = [{hooks}]
                    capabilities = ["background"]
                    [[tasks]]
                    name = "sync"
                    interval_ms = 1000
                    per_user = true
                    {payload}
                    "#
                )
                .as_bytes(),
            )
            .unwrap()
        };
        let path = Path::new("syncer.wasm");
        assert!(manifest(r#""user-link""#, "").check_tasks(path).is_ok());
        assert!(manifest("", "").check_tasks(path).is_err());
        assert!(
            manifest(r#""user-link""#, r#"payload = "x""#)
                .check_tasks(path)
                .is_err()
        );
    }

    #[test]
    fn tasks_reject_duplicates_and_zero_interval() {
        let base = |body: &str| {
            format!(
                "manifest_version = 1\nplugin_id = \"p\"\ndisplay_name = \"P\"\n\
                 version = \"0.1.0\"\nnoflex_api_version = \"0.4\"\n\
                 capabilities = [\"background\"]\n{body}"
            )
        };
        let dup = PluginManifest::from_bytes(
            base(
                "[[tasks]]\nname = \"a\"\ninterval_ms = 1\n\
                  [[tasks]]\nname = \"a\"\ninterval_ms = 2",
            )
            .as_bytes(),
        )
        .unwrap();
        assert!(dup.check_tasks(Path::new("p.wasm")).is_err());
        let zero =
            PluginManifest::from_bytes(base("[[tasks]]\nname = \"a\"\ninterval_ms = 0").as_bytes())
                .unwrap();
        assert!(zero.check_tasks(Path::new("p.wasm")).is_err());
    }
}
