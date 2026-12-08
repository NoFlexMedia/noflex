// SPDX-License-Identifier: AGPL-3.0-only
//
// What Radarr and Sonarr share: the connection a call names, errors, URLs,
// upstream refs, the profiles, folders and tags an administrator picks
// from, and the download queue. Each plugin is its own crate (a library
// crate under `plugins/` would be built as a plugin), so this file is the
// same in `noflex-acquisition-radarr` and `noflex-acquisition-sonarr`:
// change both together.

use serde_json::Value;

/// A failure, as the WIT's `plugin-error` has it, built off the guest so
/// the decision logic is testable on the host.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Unavailable(String),
    BadInput(String),
    NotFound,
    RateLimited(u32),
    Internal(String),
}

/// The WIT's `acquisition-state`, off the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Submitted,
    Searching,
    Queued,
    Downloading,
    Importing,
    PartiallyAvailable,
    Available,
    AwaitingRelease,
    Failed,
    Missing,
}

/// The WIT's `download`, off the guest.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub title: String,
    pub progress: f32,
    pub size_bytes: Option<u64>,
    pub remaining_bytes: Option<u64>,
    pub eta_seconds: Option<u64>,
    pub message: Option<String>,
    pub failed: bool,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub state: ItemState,
}

/// The WIT's `acquisition-status`, off the guest.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub upstream_ref: String,
    pub state: State,
    pub progress: Option<f32>,
    pub downloads: Vec<Download>,
    pub message: Option<String>,
    pub complete_seasons: Vec<u32>,
    pub upstream_url: Option<String>,
}

/// An external id's namespace, off the guest: those the services find
/// titles by, and `Other` for every namespace they don't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdKind {
    Tmdb,
    Tvdb,
    Imdb,
    Other,
}

impl IdKind {
    /// The kind of an `external-id` namespace.
    pub fn of(namespace: &str) -> Self {
        match namespace {
            "tmdb" => Self::Tmdb,
            "tvdb" => Self::Tvdb,
            "imdb" => Self::Imdb,
            _ => Self::Other,
        }
    }
}

/// The numeric part of a TMDb or TheTVDB id as the metadata plugins store
/// them (`movie/603`, `series/81189`), or a bare number.
pub fn numeric_id(value: &str, prefixes: &[&str]) -> Option<i64> {
    let value = value.trim();
    let rest = prefixes
        .iter()
        .find_map(|p| value.strip_prefix(p).and_then(|r| r.strip_prefix('/')))
        .unwrap_or(value);
    rest.parse::<i64>().ok().filter(|id| *id > 0)
}

/// The first id of `kind` that parses with one of `prefixes`.
pub fn find_id(ids: &[(IdKind, String)], kind: IdKind, prefixes: &[&str]) -> Option<i64> {
    ids.iter()
        .filter(|(k, _)| *k == kind)
        .find_map(|(_, v)| numeric_id(v, prefixes))
}

/// The IMDb id, as `tt` and digits.
pub fn imdb_id(ids: &[(IdKind, String)]) -> Option<String> {
    ids.iter()
        .filter(|(k, _)| *k == IdKind::Imdb)
        .map(|(_, v)| v.trim())
        .find(|v| v.starts_with("tt") && v.len() > 2 && v[2..].bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string)
}

/// One of the plugin's `[connections]`, as `host-config.read` lists it.
#[derive(Debug, Clone)]
pub struct Connection {
    pub id: String,
    pub name: String,
    /// The service's address without a trailing slash or API path.
    pub url: String,
    fields: toml::Table,
}

impl Connection {
    /// The connection `id` names in the plugin's config.
    pub fn find(config: &str, id: &str, service: &str) -> Result<Self, Error> {
        let table: toml::Table = config.parse().unwrap_or_default();
        let fields = table
            .get("connections")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(toml::Value::as_table)
            .find(|c| c.get("id").and_then(toml::Value::as_str) == Some(id))
            .cloned()
            .ok_or_else(|| {
                Error::Unavailable(format!(
                    "There's no {service} connection `{id}`; it may have been deleted."
                ))
            })?;
        let name = fields
            .get("name")
            .and_then(toml::Value::as_str)
            .unwrap_or(id)
            .to_string();
        let url = fields
            .get("url")
            .and_then(toml::Value::as_str)
            .map(site_url)
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .ok_or_else(|| {
                Error::Unavailable(format!(
                    "The {service} connection `{name}` has no URL; set one in its settings."
                ))
            })?;
        Ok(Self {
            id: id.to_string(),
            name,
            url,
            fields,
        })
    }

    /// A boolean field. Values in `config.toml` pass through as written, so
    /// a quoted `"true"` counts too.
    pub fn flag(&self, key: &str, default: bool) -> bool {
        match self.fields.get(key) {
            Some(toml::Value::Boolean(b)) => *b,
            Some(toml::Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "1" => true,
                "false" | "no" | "0" => false,
                _ => default,
            },
            _ => default,
        }
    }

    /// A text field, trimmed; `None` when unset or blank.
    pub fn text(&self, key: &str) -> Option<String> {
        let value = match self.fields.get(key)? {
            toml::Value::String(s) => s.trim().to_string(),
            toml::Value::Integer(i) => i.to_string(),
            _ => return None,
        };
        (!value.is_empty()).then_some(value)
    }

    /// A comma-separated text field (or a TOML array) as its items.
    pub fn list(&self, key: &str) -> Vec<String> {
        match self.fields.get(key) {
            Some(toml::Value::Array(items)) => items
                .iter()
                .filter_map(|v| match v {
                    toml::Value::String(s) => Some(s.trim().to_string()),
                    toml::Value::Integer(i) => Some(i.to_string()),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
                .collect(),
            _ => split_list(&self.text(key).unwrap_or_default()),
        }
    }
}

/// Comma-separated items, trimmed, blanks dropped.
pub fn split_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// An administrator's URL without a trailing slash or a pasted API path, so
/// `http://nas:7878/api/v3/` and `http://nas:7878` both work.
pub fn site_url(raw: &str) -> String {
    let mut url = raw.trim().trim_end_matches('/').to_string();
    for suffix in ["/api/v3", "/api/v1", "/api"] {
        if let Some(stripped) = url.strip_suffix(suffix) {
            url = stripped.trim_end_matches('/').to_string();
            break;
        }
    }
    url
}

/// `path` (with its query) under the v3 API of `site`.
pub fn api_url(site: &str, path: &str) -> String {
    format!("{site}/api/v3/{}", path.trim_start_matches('/'))
}

/// Percent-encodes a query value.
pub fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What an answer's status means, before its body is read as a resource.
/// `retry_after` is the `Retry-After` header in seconds, if any.
pub fn check_status(
    service: &str,
    status: u16,
    retry_after: Option<u32>,
    body: &[u8],
) -> Result<(), Error> {
    match status {
        200..=299 => Ok(()),
        401 | 403 => Err(Error::Unavailable(format!(
            "{service} refused the API key; check the connection's API key."
        ))),
        404 => Err(Error::NotFound),
        429 => Err(Error::RateLimited(retry_after.unwrap_or(30).max(1))),
        400 | 409 | 422 => Err(Error::BadInput(format!(
            "{service} refused it: {}",
            error_message(body).unwrap_or_else(|| format!("HTTP {status}"))
        ))),
        _ => Err(Error::Unavailable(match error_message(body) {
            Some(message) => format!("{service} answered {status}: {message}"),
            None => format!("{service} answered {status}."),
        })),
    }
}

/// The message in an error body: a list of validation failures
/// (`[{propertyName, errorMessage}]`) or `{message}`.
pub fn error_message(body: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let message = match &value {
        Value::Array(items) => {
            let parts: Vec<&str> = items
                .iter()
                .filter_map(|i| i.get("errorMessage").and_then(Value::as_str))
                .collect();
            (!parts.is_empty()).then(|| parts.join("; "))
        }
        Value::Object(_) => ["message", "error", "errorMessage"]
            .iter()
            .find_map(|k| value.get(*k).and_then(Value::as_str))
            .map(str::to_string),
        _ => None,
    }?;
    let message = message.trim();
    (!message.is_empty()).then(|| truncate(message, 300))
}

fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// An upstream ref: `<kind>/<id>` then `;key=value` attributes. The host
/// stores it and hands it back unchanged, so it carries what a later call
/// needs to find the item again (the id it was added under can change if
/// someone deletes and re-adds it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub kind: String,
    pub id: i64,
    pub attrs: Vec<(String, String)>,
}

impl Ref {
    pub fn new(kind: &str, id: i64) -> Self {
        Self {
            kind: kind.to_string(),
            id,
            attrs: Vec::new(),
        }
    }

    pub fn with(mut self, key: &str, value: impl ToString) -> Self {
        self.attrs.push((key.to_string(), value.to_string()));
        self
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.trim().split(';');
        let (kind, id) = parts.next()?.split_once('/')?;
        let id = id.parse().ok()?;
        let attrs = parts
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Some(Self {
            kind: kind.to_string(),
            id,
            attrs,
        })
    }
}

impl std::fmt::Display for Ref {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.kind, self.id)?;
        for (k, v) in &self.attrs {
            write!(f, ";{k}={v}")?;
        }
        Ok(())
    }
}

/// A quality profile, root folder or tag, for `connection-info`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub detail: Option<String>,
}

/// `GET qualityprofile` as choices: id, name, and the cutoff's name.
pub fn profile_choices(profiles: &Value) -> Vec<Choice> {
    array(profiles)
        .filter_map(|p| {
            let id = p.get("id")?.as_i64()?;
            let name = p.get("name")?.as_str()?.to_string();
            let cutoff = p.get("cutoff").and_then(Value::as_i64);
            let detail = cutoff
                .and_then(|c| cutoff_name(p, c))
                .map(|n| format!("Cutoff {n}"));
            Some(Choice {
                id: id.to_string(),
                name,
                detail,
            })
        })
        .collect()
}

/// The name of the quality or group a profile's cutoff points at; groups
/// carry their own id, single qualities their quality's.
fn cutoff_name(profile: &Value, cutoff: i64) -> Option<String> {
    array(profile.get("items")?).find_map(|item| {
        let quality = item.get("quality");
        let id = quality
            .and_then(|q| q.get("id"))
            .or_else(|| item.get("id"))
            .and_then(Value::as_i64)?;
        if id != cutoff {
            return None;
        }
        quality
            .and_then(|q| q.get("name"))
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string)
    })
}

/// `GET rootfolder` as choices, keyed by path since that's what an add
/// sends, with free space as detail.
pub fn root_choices(folders: &Value) -> Vec<Choice> {
    array(folders)
        .filter_map(|f| {
            let path = f.get("path")?.as_str()?.to_string();
            let free = f.get("freeSpace").and_then(Value::as_u64);
            let accessible = f.get("accessible").and_then(Value::as_bool) != Some(false);
            let detail = match (accessible, free) {
                (false, _) => Some("Inaccessible".to_string()),
                (true, Some(free)) => Some(format!("{} free", human_bytes(free))),
                (true, None) => None,
            };
            Some(Choice {
                id: path.clone(),
                name: path,
                detail,
            })
        })
        .collect()
}

/// `GET tag` as choices.
pub fn tag_choices(tags: &Value) -> Vec<Choice> {
    array(tags)
        .filter_map(|t| {
            Some(Choice {
                id: t.get("id")?.as_i64()?.to_string(),
                name: t.get("label")?.as_str()?.to_string(),
                detail: None,
            })
        })
        .collect()
}

/// The keys of the options Radarr and Sonarr share.
pub const PROFILE: &str = "profile";
pub const ROOT_FOLDER: &str = "root-folder";
pub const TAGS: &str = "tags";

/// The WIT's `option-kind`, off the guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    Choice,
    MultiChoice,
}

/// The WIT's `option-choice`, off the guest, for a service whose choices
/// all fit every request it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionChoice {
    pub value: String,
    pub label: String,
    pub detail: Option<String>,
    pub is_default: bool,
}

/// The WIT's `option-field`, off the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionField {
    pub key: &'static str,
    pub label: &'static str,
    pub description: Option<&'static str>,
    pub kind: OptionKind,
    pub choices: Vec<OptionChoice>,
}

/// What a request chose of the connection's options (`option-value`s), by
/// key; a key left out is the connection's default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chosen(pub Vec<(String, Vec<String>)>);

impl Chosen {
    /// The values chosen for `key`, blanks dropped.
    pub fn many(&self, key: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(k, _)| k == key)
            .flat_map(|(_, values)| values)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// The value chosen for a single-valued `key`.
    pub fn one(&self, key: &str) -> Option<String> {
        self.many(key).into_iter().next()
    }
}

/// The profile, root folder and tags options, each marked with what an add
/// that leaves it unset uses (see [`placement`]).
pub fn placement_options(
    service: &str,
    profiles: &[Choice],
    folders: &[Choice],
    tags: &[Choice],
    default_profile: Option<&str>,
    default_root: Option<&str>,
    default_tags: &[String],
) -> Vec<OptionField> {
    let profile = match default_profile {
        Some(wanted) => resolve_profile(profiles, wanted).map(|id| id.to_string()),
        None => only(profiles),
    };
    let root = match default_root {
        Some(wanted) => resolve_root(folders, wanted),
        None => only(folders),
    };
    // A default tag the service lacks is already a warning; the rest still apply.
    let tag_defaults: Vec<String> = default_tags
        .iter()
        .filter_map(|t| resolve_tags(tags, std::slice::from_ref(t), service).ok())
        .flatten()
        .map(|id| id.to_string())
        .collect();
    let options = |choices: &[Choice], is_default: &dyn Fn(&str) -> bool| {
        choices
            .iter()
            .map(|c| OptionChoice {
                value: c.id.clone(),
                label: c.name.clone(),
                detail: c.detail.clone(),
                is_default: is_default(&c.id),
            })
            .collect()
    };
    vec![
        OptionField {
            key: PROFILE,
            label: "Quality profile",
            description: None,
            kind: OptionKind::Choice,
            choices: options(profiles, &|id| profile.as_deref() == Some(id)),
        },
        OptionField {
            key: ROOT_FOLDER,
            label: "Root folder",
            description: None,
            kind: OptionKind::Choice,
            choices: options(folders, &|id| root.as_deref() == Some(id)),
        },
        OptionField {
            key: TAGS,
            label: "Tags",
            description: None,
            kind: OptionKind::MultiChoice,
            choices: options(tags, &|id| tag_defaults.iter().any(|t| t == id)),
        },
    ]
}

/// The id of the only choice there is, which an add with no default takes.
fn only(choices: &[Choice]) -> Option<String> {
    match choices {
        [only] => Some(only.id.clone()),
        _ => None,
    }
}

/// Sizes as an administrator reads them, in powers of 1024.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// The items of a JSON array, or none.
pub fn array(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// A profile by id or by name (case-insensitive).
pub fn resolve_profile(profiles: &[Choice], wanted: &str) -> Option<i64> {
    let wanted = wanted.trim();
    profiles
        .iter()
        .find(|p| p.id == wanted)
        .or_else(|| {
            profiles
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(wanted))
        })
        .and_then(|p| p.id.parse().ok())
}

/// A root folder by path, ignoring a trailing slash.
pub fn resolve_root(folders: &[Choice], wanted: &str) -> Option<String> {
    let norm = |p: &str| p.trim().trim_end_matches(['/', '\\']).to_string();
    let wanted = norm(wanted);
    folders
        .iter()
        .find(|f| norm(&f.id) == wanted)
        .map(|f| f.id.clone())
}

/// Tags by id or label; an unknown one is an administrator's mistake to fix,
/// so it fails rather than being dropped or created.
pub fn resolve_tags(tags: &[Choice], wanted: &[String], service: &str) -> Result<Vec<i64>, Error> {
    let mut ids = Vec::new();
    for want in wanted {
        let found = tags
            .iter()
            .find(|t| t.id == *want)
            .or_else(|| tags.iter().find(|t| t.name.eq_ignore_ascii_case(want)))
            .and_then(|t| t.id.parse::<i64>().ok())
            .ok_or_else(|| Error::BadInput(format!("{service} has no tag `{want}`.")))?;
        if !ids.contains(&found) {
            ids.push(found);
        }
    }
    Ok(ids)
}

/// Which profile, folder and tags an add uses: the request's choice, else
/// the connection's default, else the only one there is.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub profile_id: i64,
    pub root_folder: String,
    pub tags: Vec<i64>,
}

pub struct PlacementInput<'a> {
    pub service: &'a str,
    pub profiles: &'a [Choice],
    pub folders: &'a [Choice],
    pub tags: &'a [Choice],
    pub option_profile: Option<&'a str>,
    pub default_profile: Option<&'a str>,
    pub option_root: Option<&'a str>,
    pub default_root: Option<&'a str>,
    pub option_tags: &'a [String],
    pub default_tags: &'a [String],
}

pub fn placement(input: PlacementInput<'_>) -> Result<Placement, Error> {
    let service = input.service;
    let profile_id = match input.option_profile.or(input.default_profile) {
        Some(wanted) => resolve_profile(input.profiles, wanted).ok_or_else(|| {
            Error::BadInput(format!("{service} has no quality profile `{wanted}`."))
        })?,
        None => match input.profiles {
            [only] => only.id.parse().map_err(|_| {
                Error::Internal(format!("{service} profile id `{}` isn't a number", only.id))
            })?,
            [] => {
                return Err(Error::Unavailable(format!(
                    "{service} has no quality profiles."
                )));
            }
            _ => {
                return Err(Error::BadInput(format!(
                    "{service} has several quality profiles; set the connection's default profile."
                )));
            }
        },
    };
    let root_folder = match input.option_root.or(input.default_root) {
        Some(wanted) => resolve_root(input.folders, wanted)
            .ok_or_else(|| Error::BadInput(format!("{service} has no root folder `{wanted}`.")))?,
        None => match input.folders {
            [only] => only.id.clone(),
            [] => {
                return Err(Error::Unavailable(format!(
                    "{service} has no root folders; add one in {service}."
                )));
            }
            _ => {
                return Err(Error::BadInput(format!(
                    "{service} has several root folders; set the connection's default root folder."
                )));
            }
        },
    };
    let wanted_tags = if input.option_tags.is_empty() {
        input.default_tags
    } else {
        input.option_tags
    };
    let tags = resolve_tags(input.tags, wanted_tags, service)?;
    Ok(Placement {
        profile_id,
        root_folder,
        tags,
    })
}

/// What an update changes of an item the service already has: only what
/// the request's options changed, so what someone set by hand there stays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Amendment {
    pub profile_id: Option<i64>,
    pub root_folder: Option<String>,
    pub tags: Option<Vec<i64>>,
}

pub struct AmendmentInput<'a> {
    pub service: &'a str,
    pub profiles: &'a [Choice],
    pub folders: &'a [Choice],
    pub tags: &'a [Choice],
    pub before_profile: Option<&'a str>,
    pub profile: Option<&'a str>,
    pub default_profile: Option<&'a str>,
    pub before_root: Option<&'a str>,
    pub root: Option<&'a str>,
    pub default_root: Option<&'a str>,
    pub before_tags: &'a [String],
    pub option_tags: &'a [String],
    pub default_tags: &'a [String],
}

impl AmendmentInput<'_> {
    /// Whether anything it compares changed, before the service's lists are
    /// read to resolve it.
    pub fn changes(&self) -> bool {
        self.before_profile != self.profile
            || self.before_root != self.root
            || self.before_tags != self.option_tags
    }
}

/// Resolve the options that changed; one cleared falls back to the
/// connection's default, and with none it's left as it is.
pub fn amendment(input: AmendmentInput<'_>) -> Result<Amendment, Error> {
    let service = input.service;
    let profile_id = match (input.before_profile != input.profile)
        .then_some(input.profile.or(input.default_profile))
        .flatten()
    {
        Some(wanted) => Some(resolve_profile(input.profiles, wanted).ok_or_else(|| {
            Error::BadInput(format!("{service} has no quality profile `{wanted}`."))
        })?),
        None => None,
    };
    let root_folder =
        match (input.before_root != input.root)
            .then_some(input.root.or(input.default_root))
            .flatten()
        {
            Some(wanted) => Some(resolve_root(input.folders, wanted).ok_or_else(|| {
                Error::BadInput(format!("{service} has no root folder `{wanted}`."))
            })?),
            None => None,
        };
    let tags = if input.before_tags == input.option_tags {
        None
    } else {
        let wanted = if input.option_tags.is_empty() {
            input.default_tags
        } else {
            input.option_tags
        };
        Some(resolve_tags(input.tags, wanted, service)?)
    };
    Ok(Amendment {
        profile_id,
        root_folder,
        tags,
    })
}

/// `item` (a movie or series resource) with `amendment` applied, and
/// whether its folder moves, or `None` when nothing changes. A new root
/// folder keeps the item's own folder name under it.
pub fn amend(item: &Value, amendment: &Amendment) -> Option<(Value, bool)> {
    let mut put = item.clone();
    let mut changed = false;
    if let Some(profile) = amendment.profile_id
        && put.get("qualityProfileId").and_then(Value::as_i64) != Some(profile)
    {
        put["qualityProfileId"] = serde_json::json!(profile);
        changed = true;
    }
    let mut moved = false;
    let norm = |p: &str| p.trim().trim_end_matches(['/', '\\']).to_string();
    if let Some(root) = &amendment.root_folder
        && put
            .get("rootFolderPath")
            .and_then(Value::as_str)
            .is_none_or(|current| norm(current) != norm(root))
    {
        let folder = put
            .get("path")
            .and_then(Value::as_str)
            .map(norm)
            .and_then(|p| p.rsplit(['/', '\\']).next().map(str::to_string))
            .filter(|f| !f.is_empty());
        put["rootFolderPath"] = serde_json::json!(root);
        if let Some(folder) = folder {
            let separator = if root.contains('\\') && !root.contains('/') {
                '\\'
            } else {
                '/'
            };
            put["path"] = serde_json::json!(format!("{}{separator}{folder}", norm(root)));
            moved = true;
        }
        changed = true;
    }
    if let Some(tags) = &amendment.tags {
        let current: Vec<i64> = array(put.get("tags").unwrap_or(&Value::Null))
            .filter_map(Value::as_i64)
            .collect();
        if current != *tags {
            put["tags"] = serde_json::json!(tags);
            changed = true;
        }
    }
    changed.then_some((put, moved))
}

/// Warnings about a connection's defaults against what the service offers.
pub fn default_warnings(
    service: &str,
    profiles: &[Choice],
    folders: &[Choice],
    tags: &[Choice],
    default_profile: Option<&str>,
    default_root: Option<&str>,
    default_tags: &[String],
) -> Vec<String> {
    let mut warnings = Vec::new();
    match default_profile {
        Some(p) if resolve_profile(profiles, p).is_none() => warnings.push(format!(
            "The default profile `{p}` isn't one of {service}'s quality profiles."
        )),
        None if profiles.len() > 1 => warnings.push(format!(
            "{service} has several quality profiles and the connection names no default; \
             requests that don't pick one will be refused."
        )),
        _ => {}
    }
    match default_root {
        Some(r) => match resolve_root(folders, r) {
            None => warnings.push(format!(
                "The default root folder `{r}` isn't one of {service}'s root folders."
            )),
            Some(path) => {
                if folders
                    .iter()
                    .any(|f| f.id == path && f.detail.as_deref() == Some("Inaccessible"))
                {
                    warnings.push(format!(
                        "{service} can't reach the default root folder `{path}`."
                    ));
                }
            }
        },
        None if folders.len() > 1 => warnings.push(format!(
            "{service} has several root folders and the connection names no default; \
             requests that don't pick one will be refused."
        )),
        None if folders.is_empty() => {
            warnings.push(format!(
                "{service} has no root folders; add one in {service}."
            ));
        }
        None => {}
    }
    for folder in folders
        .iter()
        .filter(|f| f.detail.as_deref() == Some("Inaccessible"))
    {
        if Some(folder.id.as_str())
            != default_root
                .and_then(|r| resolve_root(folders, r))
                .as_deref()
        {
            warnings.push(format!(
                "{service} can't reach the root folder `{}`.",
                folder.id
            ));
        }
    }
    if let Err(Error::BadInput(message)) = resolve_tags(tags, default_tags, service) {
        warnings.push(format!("The default tags don't resolve: {message}"));
    }
    warnings
}

/// What one queue item says about its download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemState {
    Queued,
    Downloading,
    Importing,
    Failed,
    /// Someone told the service to ignore it; it won't import.
    Ignored,
}

/// A queue item's state from its client status and tracked state.
pub fn item_state(status: &str, tracked_state: &str) -> ItemState {
    match tracked_state {
        "importPending" | "importBlocked" | "importing" | "imported" => {
            return ItemState::Importing;
        }
        "failedPending" | "failed" => return ItemState::Failed,
        "ignored" => return ItemState::Ignored,
        _ => {}
    }
    match status.to_ascii_lowercase().as_str() {
        "failed" => ItemState::Failed,
        "completed" => ItemState::Importing,
        "downloading" | "warning" => ItemState::Downloading,
        _ => ItemState::Queued,
    }
}

/// Seconds in a .NET `TimeSpan` (`hh:mm:ss`, `d.hh:mm:ss`, fractions dropped).
pub fn timespan_secs(raw: &str) -> Option<u64> {
    let raw = raw.split('.').collect::<Vec<_>>();
    let (days, clock) = match raw.as_slice() {
        [clock] => (0, *clock),
        [first, second] if first.contains(':') => (0, *first),
        [days, clock] => (days.parse::<u64>().ok()?, *clock),
        [days, clock, _] => (days.parse::<u64>().ok()?, *clock),
        _ => return None,
    };
    let mut parts = clock.split(':').map(|p| p.parse::<u64>().ok());
    let (h, m, s) = (parts.next()??, parts.next()??, parts.next()??);
    Some(days * 86_400 + h * 3_600 + m * 60 + s)
}

/// A queue item's messages: Sonarr and Radarr put the client's warnings in
/// `statusMessages[].messages` and a failure in `errorMessage`.
fn item_messages(item: &Value) -> Option<String> {
    let mut messages: Vec<String> = array(item.get("statusMessages").unwrap_or(&Value::Null))
        .flat_map(|m| array(m.get("messages").unwrap_or(&Value::Null)))
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    if let Some(error) = item.get("errorMessage").and_then(Value::as_str) {
        messages.insert(0, error.to_string());
    }
    messages.dedup();
    (!messages.is_empty()).then(|| truncate(&messages.join(" "), 500))
}

/// `GET queue/details` as downloads, once per download: a season pack is
/// one queue item per episode, all with the pack's `downloadId` and size.
pub fn downloads(queue: &Value) -> Vec<Download> {
    let mut out: Vec<(String, Download)> = Vec::new();
    for item in array(queue) {
        let status = item.get("status").and_then(Value::as_str).unwrap_or("");
        let tracked = item
            .get("trackedDownloadState")
            .and_then(Value::as_str)
            .unwrap_or("");
        let state = item_state(status, tracked);
        if state == ItemState::Ignored {
            continue;
        }
        let key = item
            .get("downloadId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| item.get("id").map(|id| format!("queue:{id}")))
            .unwrap_or_default();
        let season = item
            .get("seasonNumber")
            .or_else(|| item.get("episode").and_then(|e| e.get("seasonNumber")))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok());
        let episode = item
            .get("episode")
            .and_then(|e| e.get("episodeNumber"))
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok());
        if let Some((_, existing)) = out.iter_mut().find(|(k, _)| *k == key && !key.is_empty()) {
            if existing.season != season {
                existing.season = None;
            }
            // More than one episode under one download is a pack.
            existing.episode = None;
            continue;
        }
        let size = item
            .get("size")
            .and_then(Value::as_f64)
            .filter(|s| *s > 0.0)
            .map(|s| s as u64);
        let left = item
            .get("sizeleft")
            .and_then(Value::as_f64)
            .map(|s| s.max(0.0) as u64);
        let progress = match (size, left) {
            (Some(size), Some(left)) => (size.saturating_sub(left) as f64 / size as f64) as f32,
            _ => 0.0,
        };
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Download")
            .to_string();
        out.push((
            key,
            Download {
                title,
                progress: progress.clamp(0.0, 1.0),
                size_bytes: size,
                remaining_bytes: size.and(left),
                eta_seconds: item
                    .get("timeleft")
                    .and_then(Value::as_str)
                    .and_then(timespan_secs),
                message: item_messages(item),
                failed: state == ItemState::Failed,
                season,
                episode,
                state,
            },
        ));
    }
    out.into_iter().map(|(_, d)| d).collect()
}

/// What a set of downloads says together: a state, overall progress (only
/// when every download's size is known), and the message most worth
/// showing. A failed download is `failed` only when the service won't grab
/// another itself (`autoRedownloadFailed`); otherwise it's searching again.
pub fn downloads_state(
    downloads: &[Download],
    redownloads_failed: bool,
) -> Option<(State, Option<f32>, Option<String>)> {
    if downloads.is_empty() {
        return None;
    }
    let any = |s: ItemState| downloads.iter().any(|d| d.state == s);
    let state = if any(ItemState::Downloading) {
        State::Downloading
    } else if any(ItemState::Importing) {
        State::Importing
    } else if any(ItemState::Queued) {
        State::Queued
    } else if redownloads_failed {
        State::Searching
    } else {
        State::Failed
    };
    let progress = if downloads.iter().all(|d| d.size_bytes.is_some()) {
        let total: u64 = downloads.iter().filter_map(|d| d.size_bytes).sum();
        let left: u64 = downloads.iter().filter_map(|d| d.remaining_bytes).sum();
        (total > 0).then(|| (total.saturating_sub(left) as f64 / total as f64) as f32)
    } else {
        None
    };
    let wanted = match state {
        State::Importing => ItemState::Importing,
        State::Failed | State::Searching => ItemState::Failed,
        _ => ItemState::Downloading,
    };
    let message = downloads
        .iter()
        .filter(|d| d.state == wanted)
        .chain(downloads.iter())
        .find_map(|d| d.message.clone());
    Some((state, progress, message))
}

/// Whether the service grabs another release when a download fails, from
/// `GET config/downloadclient`; it does by default.
pub fn redownloads_failed(config: &Value) -> bool {
    config
        .get("autoRedownloadFailed")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// The app a `GET system/status` names, refusing the other *arr: pointing
/// a Radarr connection at Sonarr is easy to do and fails confusingly later.
pub fn check_app(status: &Value, expected: &str) -> Result<Option<String>, Error> {
    let app = status.get("appName").and_then(Value::as_str).unwrap_or("");
    if !app.eq_ignore_ascii_case(expected) {
        let found = if app.is_empty() {
            "something else"
        } else {
            app
        };
        return Err(Error::BadInput(format!(
            "This URL answers as {found}, not {expected}; point the connection at {expected}."
        )));
    }
    Ok(status
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_string))
}

/// Unix seconds of an RFC 3339 / ISO 8601 UTC timestamp as the *arr and
/// Seerr write them (`2024-05-01T12:00:00Z`, fractions and offsets allowed).
pub fn unix_secs(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    let (date, rest) = raw.split_at_checked(10)?;
    let mut d = date.split('-');
    let (y, mo, day) = (
        d.next()?.parse::<i64>().ok()?,
        d.next()?.parse::<i64>().ok()?,
        d.next()?.parse::<i64>().ok()?,
    );
    let rest = rest.strip_prefix(['T', 't', ' ']).unwrap_or(rest);
    let (clock, offset) = match rest.find(['Z', 'z', '+', '-']) {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    let mut c = clock.split(':');
    let h = c
        .next()
        .filter(|s| !s.is_empty())
        .map_or(Some(0), |s| s.parse::<i64>().ok())?;
    let mi = c.next().map_or(Some(0), |s| s.parse::<i64>().ok())?;
    let s = c
        .next()
        .map_or(Some(0), |s| s.split('.').next()?.parse::<i64>().ok())?;
    let offset_secs = match offset.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let mut o = offset[1..].split(':');
            let oh = o.next()?.parse::<i64>().ok()?;
            let om = o.next().map_or(Some(0), |s| s.parse::<i64>().ok())?;
            let secs = oh * 3600 + om * 60;
            if sign == '+' { secs } else { -secs }
        }
        _ => 0,
    };
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3_600 + mi * 60 + s - offset_secs)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn choice(id: &str, name: &str) -> Choice {
        Choice {
            id: id.into(),
            name: name.into(),
            detail: None,
        }
    }

    #[test]
    fn options_mark_what_an_unset_option_falls_back_to() {
        let profiles = [choice("4", "HD-1080p"), choice("6", "Ultra-HD")];
        let folders = [choice("/tv", "/tv")];
        let tags = [choice("2", "requested"), choice("3", "kids")];
        let defaults = |fields: &[OptionField]| -> Vec<(&str, Vec<String>)> {
            fields
                .iter()
                .map(|f| {
                    let on = f.choices.iter().filter(|c| c.is_default);
                    (f.key, on.map(|c| c.value.clone()).collect())
                })
                .collect()
        };
        let fields = placement_options(
            "Sonarr",
            &profiles,
            &folders,
            &tags,
            Some("ultra-hd"),
            None,
            &["requested".into(), "gone".into()],
        );
        assert_eq!(
            defaults(&fields),
            vec![
                (PROFILE, vec!["6".to_string()]),
                // The only folder is what an add without a default takes.
                (ROOT_FOLDER, vec!["/tv".to_string()]),
                (TAGS, vec!["2".to_string()]),
            ]
        );
        assert_eq!(fields[2].kind, OptionKind::MultiChoice);
        // Several profiles and no default: an add refuses, so none is marked.
        let fields = placement_options("Sonarr", &profiles, &folders, &tags, None, None, &[]);
        assert!(fields[0].choices.iter().all(|c| !c.is_default));
    }

    #[test]
    fn chosen_values_drop_blanks_and_other_keys() {
        let chosen = Chosen(vec![
            (PROFILE.into(), vec![" ".into(), "6".into()]),
            (TAGS.into(), vec!["2".into(), "3".into()]),
            ("unknown".into(), vec!["x".into()]),
        ]);
        assert_eq!(chosen.one(PROFILE).as_deref(), Some("6"));
        assert_eq!(chosen.many(TAGS), vec!["2", "3"]);
        assert_eq!(chosen.one(ROOT_FOLDER), None);
        assert_eq!(IdKind::of("tvdb"), IdKind::Tvdb);
        assert_eq!(IdKind::of("open-library"), IdKind::Other);
    }

    #[test]
    fn connections_read_typed_and_quoted_values() {
        let config = r#"
            [[connections]]
            id = "a"
            name = "Main"
            url = "http://nas:7878/api/v3/"
            quality_4k = true
            default_tags = "anime, 4k ,"

            [[connections]]
            id = "b"
            name = "Other"
            url = "http://other"
            quality_4k = "false"
        "#;
        let a = Connection::find(config, "a", "Radarr").expect("a");
        assert_eq!(a.url, "http://nas:7878");
        assert!(a.flag("quality_4k", false));
        assert_eq!(a.list("default_tags"), vec!["anime", "4k"]);
        let b = Connection::find(config, "b", "Radarr").expect("b");
        assert!(!b.flag("quality_4k", true));
        assert!(b.flag("search_on_add", true));
        assert!(matches!(
            Connection::find(config, "c", "Radarr"),
            Err(Error::Unavailable(_))
        ));
        assert!(matches!(
            Connection::find("[[connections]]\nid = \"x\"\n", "x", "Radarr"),
            Err(Error::Unavailable(_))
        ));
    }

    #[test]
    fn ids_parse_as_the_metadata_plugins_store_them() {
        let ids = vec![
            (IdKind::Tvdb, "series/81189".to_string()),
            (IdKind::Tmdb, "tv/1399".to_string()),
            (IdKind::Imdb, "tt0944947".to_string()),
        ];
        assert_eq!(find_id(&ids, IdKind::Tvdb, &["series"]), Some(81189));
        assert_eq!(find_id(&ids, IdKind::Tmdb, &["tv"]), Some(1399));
        assert_eq!(find_id(&ids, IdKind::Tmdb, &["movie"]), None);
        assert_eq!(numeric_id("603", &["movie"]), Some(603));
        assert_eq!(imdb_id(&ids).as_deref(), Some("tt0944947"));
    }

    #[test]
    fn refs_round_trip() {
        let r = Ref::new("series", 12)
            .with("tvdb", 81189)
            .with("episodes", "1x2,1x3");
        let text = r.to_string();
        assert_eq!(text, "series/12;tvdb=81189;episodes=1x2,1x3");
        assert_eq!(Ref::parse(&text), Some(r));
        assert_eq!(Ref::parse("nonsense"), None);
    }

    #[test]
    fn status_codes_map_to_errors() {
        assert_eq!(check_status("Radarr", 200, None, b""), Ok(()));
        assert!(matches!(
            check_status("Radarr", 401, None, b""),
            Err(Error::Unavailable(m)) if m.contains("API key")
        ));
        assert_eq!(check_status("Radarr", 404, None, b""), Err(Error::NotFound));
        assert_eq!(
            check_status("Radarr", 429, Some(12), b""),
            Err(Error::RateLimited(12))
        );
        let body = br#"[{"propertyName":"Path","errorMessage":"Path is already configured for an existing movie"}]"#;
        assert_eq!(
            check_status("Radarr", 400, None, body),
            Err(Error::BadInput(
                "Radarr refused it: Path is already configured for an existing movie".into()
            ))
        );
        assert!(matches!(
            check_status("Radarr", 503, None, br#"{"message":"down"}"#),
            Err(Error::Unavailable(m)) if m == "Radarr answered 503: down"
        ));
    }

    fn choices(pairs: &[(&str, &str)]) -> Vec<Choice> {
        pairs
            .iter()
            .map(|(id, name)| Choice {
                id: id.to_string(),
                name: name.to_string(),
                detail: None,
            })
            .collect()
    }

    #[test]
    fn an_update_changes_only_what_the_request_changed() {
        let profiles = choices(&[("1", "Any"), ("4", "HD-1080p")]);
        let folders = choices(&[("/movies", "/movies"), ("/uhd", "/uhd")]);
        let tags = choices(&[("3", "requested"), ("7", "kids")]);
        let input = |profile, root, option_tags: &'static [String]| AmendmentInput {
            service: "Radarr",
            profiles: &profiles,
            folders: &folders,
            tags: &tags,
            before_profile: Some("HD-1080p"),
            profile,
            default_profile: None,
            before_root: None,
            root,
            default_root: None,
            before_tags: &[],
            option_tags,
            default_tags: &[],
        };
        let same = input(Some("HD-1080p"), None, &[]);
        assert!(!same.changes());
        assert_eq!(amendment(same).expect("nothing"), Amendment::default());
        static NONE: [String; 0] = [];
        let changed = amendment(input(Some("Any"), Some("/uhd/"), &NONE)).expect("resolves");
        assert_eq!(changed.profile_id, Some(1));
        assert_eq!(changed.root_folder.as_deref(), Some("/uhd"));
        assert_eq!(changed.tags, None);
        assert!(matches!(
            amendment(input(Some("Ultra"), None, &NONE)),
            Err(Error::BadInput(_))
        ));

        let item = json!({
            "id": 12,
            "qualityProfileId": 4,
            "rootFolderPath": "/movies/",
            "path": "/movies/The Matrix (1999)",
            "tags": [3],
            "kept": true,
        });
        let (put, moved) = amend(
            &item,
            &Amendment {
                profile_id: Some(1),
                root_folder: Some("/uhd".into()),
                tags: Some(vec![7]),
            },
        )
        .expect("changes");
        assert!(moved);
        assert_eq!(put["path"], "/uhd/The Matrix (1999)");
        assert_eq!(put["qualityProfileId"], 1);
        assert_eq!(put["tags"], json!([7]));
        assert_eq!(put["kept"], true, "fields it doesn't model survive");
        assert_eq!(
            amend(
                &item,
                &Amendment {
                    profile_id: Some(4),
                    root_folder: Some("/movies".into()),
                    tags: Some(vec![3]),
                },
            ),
            None,
            "what's already so isn't written back"
        );
    }

    #[test]
    fn placement_prefers_the_request_then_the_default_then_the_only_one() {
        let profiles = choices(&[("1", "Any"), ("4", "HD-1080p")]);
        let folders = choices(&[("/movies", "/movies")]);
        let tags = choices(&[("3", "requested"), ("7", "kids")]);
        let input = |option_profile, option_tags: &'static [String]| PlacementInput {
            service: "Radarr",
            profiles: &profiles,
            folders: &folders,
            tags: &tags,
            option_profile,
            default_profile: Some("hd-1080p"),
            option_root: None,
            default_root: None,
            option_tags,
            default_tags: &[],
        };
        let p = placement(input(None, &[])).expect("default");
        assert_eq!(p.profile_id, 4);
        assert_eq!(p.root_folder, "/movies");
        assert!(p.tags.is_empty());
        static KIDS: [String; 0] = [];
        assert_eq!(
            placement(input(Some("1"), &KIDS)).expect("id").profile_id,
            1
        );
        assert!(matches!(
            placement(input(Some("Ultra"), &[])),
            Err(Error::BadInput(_))
        ));
        let several = PlacementInput {
            default_profile: None,
            ..input(None, &[])
        };
        assert!(matches!(placement(several), Err(Error::BadInput(m)) if m.contains("several")));
        assert_eq!(
            resolve_tags(&tags, &["KIDS".into(), "3".into()], "Radarr"),
            Ok(vec![7, 3])
        );
        assert!(resolve_tags(&tags, &["nope".into()], "Radarr").is_err());
    }

    #[test]
    fn choices_carry_cutoffs_and_free_space() {
        let profiles = json!([{
            "id": 4, "name": "HD-1080p", "cutoff": 7,
            "items": [
                {"quality": {"id": 7, "name": "Bluray-1080p"}, "allowed": true},
                {"id": 1000, "name": "WEB 1080p", "items": []}
            ]
        }]);
        assert_eq!(
            profile_choices(&profiles)[0].detail.as_deref(),
            Some("Cutoff Bluray-1080p")
        );
        let folders = json!([
            {"id": 1, "path": "/movies", "accessible": true, "freeSpace": 1_649_267_441_664u64},
            {"id": 2, "path": "/gone", "accessible": false, "freeSpace": 0}
        ]);
        let roots = root_choices(&folders);
        assert_eq!(roots[0].detail.as_deref(), Some("1.5 TB free"));
        assert_eq!(roots[1].detail.as_deref(), Some("Inaccessible"));
        let warnings = default_warnings("Radarr", &[], &roots, &[], None, Some("/movies/"), &[]);
        assert_eq!(
            warnings,
            vec!["Radarr can't reach the root folder `/gone`."]
        );
    }

    #[test]
    fn item_states_follow_tracked_state_first() {
        assert_eq!(
            item_state("completed", "importBlocked"),
            ItemState::Importing
        );
        assert_eq!(
            item_state("downloading", "downloading"),
            ItemState::Downloading
        );
        assert_eq!(item_state("warning", "downloading"), ItemState::Downloading);
        assert_eq!(item_state("queued", "downloading"), ItemState::Queued);
        assert_eq!(item_state("paused", ""), ItemState::Queued);
        assert_eq!(item_state("delay", ""), ItemState::Queued);
        assert_eq!(item_state("failed", "downloading"), ItemState::Failed);
        assert_eq!(item_state("completed", "failedPending"), ItemState::Failed);
        assert_eq!(item_state("completed", "ignored"), ItemState::Ignored);
    }

    #[test]
    fn timespans_parse() {
        assert_eq!(timespan_secs("00:05:30"), Some(330));
        assert_eq!(timespan_secs("1.02:00:00"), Some(93_600));
        assert_eq!(timespan_secs("00:00:10.5000000"), Some(10));
        assert_eq!(timespan_secs("soon"), None);
    }

    #[test]
    fn timestamps_parse() {
        assert_eq!(unix_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_secs("2024-05-01T12:00:00.000Z"), Some(1_714_564_800));
        assert_eq!(unix_secs("2024-05-01T14:00:00+02:00"), Some(1_714_564_800));
        assert_eq!(unix_secs("2024-05-01"), Some(1_714_521_600));
        assert_eq!(unix_secs("yesterday"), None);
    }

    #[test]
    fn check_app_refuses_the_other_arr() {
        let sonarr = json!({"appName": "Sonarr", "version": "4.0.9"});
        assert!(matches!(
            check_app(&sonarr, "Radarr"),
            Err(Error::BadInput(m)) if m.contains("Sonarr")
        ));
        assert_eq!(check_app(&sonarr, "Sonarr"), Ok(Some("4.0.9".into())));
    }
}
