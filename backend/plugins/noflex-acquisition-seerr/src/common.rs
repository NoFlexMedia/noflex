// SPDX-License-Identifier: AGPL-3.0-only
//
// The plumbing Seerr shares with the Radarr and Sonarr plugins (whose
// `common.rs` this is a subset of): the connection a call names, errors,
// URLs, upstream refs and download states, off the guest so they're
// testable on the host.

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
    PendingUpstream,
    DeclinedUpstream,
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

/// An external id's namespace, off the guest: those Seerr knows titles by,
/// and `Other` for every namespace it doesn't.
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

    /// The `external-id` namespace; none for `Other`.
    pub fn namespace(self) -> Option<&'static str> {
        match self {
            Self::Tmdb => Some("tmdb"),
            Self::Tvdb => Some("tvdb"),
            Self::Imdb => Some("imdb"),
            Self::Other => None,
        }
    }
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

/// `path` (with its query) under the v1 API of `site`.
pub fn api_url(site: &str, path: &str) -> String {
    format!("{site}/api/v1/{}", path.trim_start_matches('/'))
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
        // Seerr answers 403 both for a bad key and for a key whose user may
        // not do this; its message says which.
        401 | 403 => Err(Error::Unavailable(match error_message(body) {
            Some(message) => format!(
                "{service} refused it: {message} Check the connection's API key and its user's permissions."
            ),
            None => format!(
                "{service} refused the API key; check the connection's API key and its user's permissions."
            ),
        })),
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
    use super::*;

    #[test]
    fn connections_read_typed_and_quoted_values() {
        let config = r#"
            [[connections]]
            id = "a"
            name = "Main"
            url = "http://nas:5055/api/v1/"
            create_missing_users = "true"
            default_radarr_server = 0
        "#;
        let a = Connection::find(config, "a", "Seerr").expect("a");
        assert_eq!(a.url, "http://nas:5055");
        assert!(a.flag("create_missing_users", false));
        // Server 0 is a real server, not unset.
        assert_eq!(a.text("default_radarr_server").as_deref(), Some("0"));
        assert_eq!(a.text("default_sonarr_server"), None);
        assert!(matches!(
            Connection::find(config, "b", "Seerr"),
            Err(Error::Unavailable(_))
        ));
        assert_eq!(
            api_url(&a.url, "request?take=50"),
            "http://nas:5055/api/v1/request?take=50"
        );
    }

    #[test]
    fn refs_round_trip() {
        let r = Ref::new("request", 42)
            .with("type", "tv")
            .with("tmdb", 1399)
            .with("4k", 1);
        assert_eq!(r.to_string(), "request/42;type=tv;tmdb=1399;4k=1");
        assert_eq!(Ref::parse(&r.to_string()), Some(r));
    }

    #[test]
    fn status_codes_map_to_errors() {
        assert!(matches!(
            check_status("Seerr", 403, None, br#"{"message":"You do not have permission to access this endpoint."}"#),
            Err(Error::Unavailable(m)) if m.starts_with("Seerr refused it: You do not have permission")
        ));
        assert_eq!(check_status("Seerr", 404, None, b""), Err(Error::NotFound));
        assert_eq!(
            check_status(
                "Seerr",
                409,
                None,
                br#"{"message":"Only pending requests can be approved or declined."}"#
            ),
            Err(Error::BadInput(
                "Seerr refused it: Only pending requests can be approved or declined.".into()
            ))
        );
    }

    #[test]
    fn download_states_and_times_parse() {
        assert_eq!(item_state("downloading", ""), ItemState::Downloading);
        assert_eq!(item_state("queued", ""), ItemState::Queued);
        assert_eq!(item_state("completed", ""), ItemState::Importing);
        assert_eq!(item_state("failed", ""), ItemState::Failed);
        assert_eq!(timespan_secs("01:00:05"), Some(3_605));
        assert_eq!(unix_secs("2024-05-01T12:00:00.000Z"), Some(1_714_564_800));
    }
}
