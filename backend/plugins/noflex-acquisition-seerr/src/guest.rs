// SPDX-License-Identifier: AGPL-3.0-only
//
// Seerr guest: the WIT glue, Seerr's HTTP API and host-storage. Every
// decision is in `crate::seerr` and `crate::common`.

use std::collections::HashMap;

use exports::noflex::plugin::{acquisition, background};
use noflex::plugin::{
    host_config, host_log, host_net, host_secrets,
    host_storage::{self, Operation, PutValue, Scope},
    types::{ExternalId, PluginError, WorkKind},
};
use noflex_plugin_sdk::Shared;
use serde_json::Value;

use crate::{
    common::{self, Chosen, Connection, Error, IdKind, Ref},
    seerr::{self, MediaType, Posted, RequestPlan, ServerKind, request_status},
};

// WASI 0.3's random numbers make the passwords of accounts created for
// requesters.
wit_bindgen::generate!({
    inline: r#"
        package noflex:seerr;

        world seerr {
            include noflex:plugin/acquisition-plugin@0.1.0;
            import wasi:random/random@0.3.0;
        }
    "#,
    path: "../../crates/noflex-plugin-wit/wit",
    world: "noflex:seerr/seerr",
    generate_all,
});

/// Embedded plugin manifest, preserved as a custom section in the final
/// component so the host can read it without a post-build step.
#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

const SERVICE: &str = "Seerr";
const TIMEOUT_MS: u32 = 15_000;
/// How long a request id is remembered against Seerr's request: the
/// store's longest TTL. A request older than that is long settled.
const REMEMBER_SECS: u32 = 365 * 24 * 60 * 60;
/// How long a requester's Seerr user is remembered; a week bounds how long
/// a remapped or deleted account goes unnoticed.
const USER_SECS: u32 = 7 * 24 * 60 * 60;
/// Titles change rarely; a month keeps mirrored requests cheap.
const TITLE_SECS: u32 = 30 * 24 * 60 * 60;
/// Seerr's request list, 50 at a time; 20 pages (1,000 requests) keeps a
/// first full mirror well inside the call's deadline.
const PAGE_SIZE: u32 = 50;
const MAX_PAGES: u32 = 20;
/// Titles looked up per `list-requests`; the rest come next time.
const MAX_TITLE_LOOKUPS: usize = 20;

/// API keys by connection id, read once: every secret read is audit-logged,
/// and a changed key reloads the plugin.
static KEYS: Shared<HashMap<String, String>> = Shared::new(HashMap::new);

impl From<Error> for PluginError {
    fn from(error: Error) -> Self {
        match error {
            Error::Unavailable(m) => PluginError::Unavailable(m),
            Error::BadInput(m) => PluginError::BadInput(m),
            Error::NotFound => PluginError::NotFound,
            Error::RateLimited(s) => PluginError::RateLimited(s),
            Error::Internal(m) => PluginError::Internal(m),
        }
    }
}

fn log(level: host_log::Level, message: &str, fields: &[(&str, String)]) {
    let fields: Vec<(String, String)> = fields
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    host_log::log(level, "seerr", message, &fields);
}

fn describe_error(error: &PluginError) -> String {
    match error {
        PluginError::Unavailable(m)
        | PluginError::BadInput(m)
        | PluginError::Internal(m)
        | PluginError::Trapped(m)
        | PluginError::CapabilityDenied(m) => m.clone(),
        PluginError::NotFound => "not found".into(),
        PluginError::RateLimited(s) => format!("rate limited for {s} s"),
    }
}

/// One connection's Seerr, ready to call.
struct Api {
    connection: Connection,
    key: String,
}

impl Api {
    async fn open(connection_id: &str) -> Result<Self, Error> {
        let connection = Connection::find(&host_config::read(), connection_id, SERVICE)?;
        let key = match KEYS.with(|keys| keys.get(connection_id).cloned()) {
            Some(key) => key,
            None => {
                let secret = format!("connection/{connection_id}/api_key");
                let key = host_secrets::read(secret)
                    .await
                    .ok()
                    .map(|k| k.trim().to_string())
                    .filter(|k| !k.is_empty())
                    .ok_or_else(|| {
                        Error::Unavailable(format!(
                            "The Seerr connection `{}` has no API key; set one in its settings.",
                            connection.name
                        ))
                    })?;
                KEYS.with(|keys| keys.insert(connection_id.to_string(), key.clone()));
                key
            }
        };
        Ok(Self { connection, key })
    }

    fn site(&self) -> &str {
        &self.connection.url
    }

    /// One call, its status and body unread.
    async fn send_raw(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Option<u32>, Vec<u8>), Error> {
        let mut headers = vec![
            ("x-api-key".to_string(), self.key.clone()),
            ("accept".to_string(), "application/json".to_string()),
            ("user-agent".to_string(), "NoFlex".to_string()),
        ];
        if body.is_some() {
            headers.push(("content-type".into(), "application/json".into()));
        }
        let response = host_net::request(host_net::HttpRequest {
            method: method.to_string(),
            url: common::api_url(self.site(), path),
            headers,
            body: body.map(|b| b.to_string().into_bytes()),
            timeout_ms: Some(TIMEOUT_MS),
        })
        .await
        .map_err(|e| {
            Error::Unavailable(format!(
                "Couldn't reach Seerr at {}: {}",
                self.site(),
                describe_error(&e)
            ))
        })?;
        let retry_after = response
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
            .and_then(|(_, v)| v.trim().parse().ok());
        Ok((response.status, retry_after, response.body))
    }

    async fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Error> {
        let (status, retry_after, body) = self.send_raw(method, path, body).await?;
        common::check_status(SERVICE, status, retry_after, &body)?;
        if body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&body).map_err(|e| {
            Error::Internal(format!("Seerr answered {path} with unreadable JSON: {e}"))
        })
    }

    async fn get(&self, path: &str) -> Result<Value, Error> {
        self.send("GET", path, None).await
    }

    /// A request, or `None` when Seerr no longer has it.
    async fn request(&self, id: i64) -> Result<Option<Value>, Error> {
        match self.get(&format!("request/{id}")).await {
            Ok(request) => Ok(Some(request)),
            Err(Error::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// A title's details: its `mediaInfo` is what Seerr has of it.
    async fn details(&self, media: MediaType, tmdb_id: i64) -> Result<Option<Value>, Error> {
        match self.get(&format!("{}/{tmdb_id}", media.as_str())).await {
            Ok(details) => Ok(Some(details)),
            Err(Error::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn media_info(&self, media: MediaType, tmdb_id: i64) -> Result<Option<Value>, Error> {
        Ok(self
            .details(media, tmdb_id)
            .await?
            .and_then(|d| d.get("mediaInfo").cloned())
            .filter(Value::is_object))
    }

    async fn servers(&self, kind: ServerKind) -> Result<Vec<seerr::Server>, Error> {
        Ok(seerr::servers(
            kind,
            &self.get(&format!("service/{}", kind.as_str())).await?,
        ))
    }

    async fn server_details(
        &self,
        kind: ServerKind,
        id: i64,
    ) -> Result<seerr::ServerDetails, Error> {
        Ok(seerr::server_details(
            &self.get(&format!("service/{}/{id}", kind.as_str())).await?,
        ))
    }

    /// The requester's Seerr user: remembered, else found by email, then by
    /// username, else (when the connection says so) created. `None` sends
    /// the request as the key's own user. Failing to find one never fails
    /// the request.
    async fn user(&self, requester: &acquisition::Requester) -> Option<i64> {
        let key = format!("user/{}/{}", self.connection.id, requester.user_id);
        if let Ok(Some(entry)) = host_storage::get(Scope::Plugin, key.clone()).await
            && let Some(id) = std::str::from_utf8(&entry.value)
                .ok()
                .and_then(|v| v.parse::<i64>().ok())
        {
            return Some(id);
        }
        let found = match self.find_user(requester).await {
            Ok(found) => found,
            Err(e) => {
                log(
                    host_log::Level::Warn,
                    "couldn't look up a requester's Seerr user",
                    &[
                        ("connection", self.connection.id.clone()),
                        ("error", format!("{e:?}")),
                    ],
                );
                None
            }
        };
        let id = match found {
            Some(id) => Some(id),
            None if self.connection.flag("create_missing_users", false) => {
                match self.create_user(requester).await {
                    Ok(id) => id,
                    Err(e) => {
                        log(
                            host_log::Level::Warn,
                            "couldn't create a Seerr user for a requester",
                            &[
                                ("connection", self.connection.id.clone()),
                                ("error", format!("{e:?}")),
                            ],
                        );
                        None
                    }
                }
            }
            None => None,
        }?;
        let _ = host_storage::apply(
            Scope::Plugin,
            vec![Operation::Put(PutValue {
                key,
                value: id.to_string().into_bytes(),
                ttl_secs: Some(USER_SECS),
            })],
        )
        .await;
        Some(id)
    }

    async fn find_user(&self, requester: &acquisition::Requester) -> Result<Option<i64>, Error> {
        if let Some(email) = requester.email.as_deref().filter(|e| !e.trim().is_empty()) {
            let page = self.search_users(email).await?;
            if let Some(id) = seerr::user_by_email(&page, email) {
                return Ok(Some(id));
            }
        }
        if requester.username.trim().is_empty() {
            return Ok(None);
        }
        let page = self.search_users(&requester.username).await?;
        Ok(seerr::user_by_username(&page, &requester.username))
    }

    async fn search_users(&self, query: &str) -> Result<Value, Error> {
        self.get(&format!("user?take=50&q={}", common::encode(query.trim())))
            .await
    }

    async fn create_user(&self, requester: &acquisition::Requester) -> Result<Option<i64>, Error> {
        let wanted = seerr::Requester {
            username: requester.username.clone(),
            email: requester.email.clone(),
        };
        let Some(body) = seerr::new_user(&wanted, &password()) else {
            return Ok(None);
        };
        match self.send("POST", "user", Some(&body)).await {
            Ok(user) => {
                log(
                    host_log::Level::Info,
                    "created a Seerr user for a requester",
                    &[("connection", self.connection.id.clone())],
                );
                Ok(user.get("id").and_then(Value::as_i64))
            }
            // Someone made it meanwhile.
            Err(Error::BadInput(_)) => {
                let email = requester.email.clone().unwrap_or_default();
                Ok(seerr::user_by_email(
                    &self.search_users(&email).await?,
                    &email,
                ))
            }
            Err(e) => Err(e),
        }
    }

    /// Post a request, and once more as the key's own user if Seerr won't
    /// take it in the requester's name (they may lack a permission NoFlex
    /// already granted by approving it).
    async fn post(&self, plan: &mut RequestPlan) -> Result<Posted, Error> {
        let (status, _, body) = self
            .send_raw("POST", "request", Some(&seerr::request_body(plan)))
            .await?;
        let outcome = seerr::posted(status, &body);
        if let Posted::Refused(message) = &outcome
            && plan.user_id.is_some()
        {
            log(
                host_log::Level::Info,
                "Seerr refused a request in its requester's name; sending it as the key's user",
                &[
                    ("connection", self.connection.id.clone()),
                    ("reason", message.clone()),
                ],
            );
            plan.user_id = None;
            let (status, _, body) = self
                .send_raw("POST", "request", Some(&seerr::request_body(plan)))
                .await?;
            return Ok(seerr::posted(status, &body));
        }
        Ok(outcome)
    }

    /// A ref's status; `seasons` scopes a series' state.
    async fn status(&self, reference: &Ref, seasons: &[u32]) -> Result<common::Status, Error> {
        match reference.kind.as_str() {
            "request" => match self.request(reference.id).await? {
                Some(request) => seerr::request_state(self.site(), &request, seasons),
                None => Ok(seerr::missing(&reference.to_string())),
            },
            "media" => {
                let media = reference
                    .attr("type")
                    .and_then(MediaType::parse)
                    .unwrap_or(MediaType::Movie);
                let info = self.media_info(media, reference.id).await?;
                Ok(seerr::title_state(
                    self.site(),
                    reference,
                    info.as_ref(),
                    seasons,
                ))
            }
            _ => Ok(seerr::missing(&reference.to_string())),
        }
    }

    /// A title's name and year, for mirrored requests, cached.
    async fn title(
        &self,
        media: MediaType,
        ids: &[(IdKind, String)],
    ) -> Option<(String, Option<i32>)> {
        let tmdb = seerr::tmdb_id(media, ids).ok()?;
        let key = format!("title/{}/{tmdb}", media.as_str());
        if let Ok(Some(entry)) = host_storage::get(Scope::Plugin, key.clone()).await
            && let Ok(text) = String::from_utf8(entry.value)
        {
            let (title, year) = text.split_once('\t').unwrap_or((&text, ""));
            return Some((title.to_string(), year.parse().ok()));
        }
        let details = self.details(media, tmdb).await.ok()??;
        let (title, date) = match media {
            MediaType::Movie => ("title", "releaseDate"),
            MediaType::Tv => ("name", "firstAirDate"),
        };
        let title = details.get(title)?.as_str()?.to_string();
        let year = details
            .get(date)
            .and_then(Value::as_str)
            .and_then(|d| d.get(..4))
            .and_then(|y| y.parse::<i32>().ok());
        let cached = format!(
            "{title}\t{}",
            year.map(|y| y.to_string()).unwrap_or_default()
        );
        let _ = host_storage::apply(
            Scope::Plugin,
            vec![Operation::Put(PutValue {
                key,
                value: cached.into_bytes(),
                ttl_secs: Some(TITLE_SECS),
            })],
        )
        .await;
        Some((title, year))
    }
}

/// A password nobody is told, for an account made for a requester.
fn password() -> String {
    wasi::random::random::get_random_bytes(24)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn ids(external: &[ExternalId]) -> Vec<(IdKind, String)> {
    external
        .iter()
        .map(|id| (IdKind::of(&id.namespace), id.value.clone()))
        .collect()
}

fn external_ids(ids: Vec<(IdKind, String)>) -> Vec<ExternalId> {
    ids.into_iter()
        .filter_map(|(kind, value)| {
            Some(ExternalId {
                namespace: kind.namespace()?.into(),
                value,
            })
        })
        .collect()
}

fn chosen(options: &acquisition::AcquisitionOptions) -> Chosen {
    Chosen(
        options
            .values
            .iter()
            .map(|v| (v.key.clone(), v.values.clone()))
            .collect(),
    )
}

fn media_type(kind: WorkKind) -> Result<MediaType, Error> {
    match kind {
        WorkKind::Movie => Ok(MediaType::Movie),
        WorkKind::Series => Ok(MediaType::Tv),
        _ => Err(Error::BadInput("Seerr takes only films and series.".into())),
    }
}

fn request_key(connection: &str, request_id: &str) -> String {
    format!("request/{connection}/{request_id}")
}

async fn recall(connection: &str, request_id: &str) -> Option<Ref> {
    let entry = host_storage::get(Scope::Plugin, request_key(connection, request_id))
        .await
        .ok()??;
    Ref::parse(std::str::from_utf8(&entry.value).ok()?)
}

async fn remember(connection: &str, request_id: &str, reference: &str) {
    let written = host_storage::apply(
        Scope::Plugin,
        vec![Operation::Put(PutValue {
            key: request_key(connection, request_id),
            value: reference.as_bytes().to_vec(),
            ttl_secs: Some(REMEMBER_SECS),
        })],
    )
    .await;
    if !matches!(written, Ok(host_storage::Outcome::Applied)) {
        // Only a shortcut is lost: a repeat finds Seerr's request as a
        // duplicate.
        log(
            host_log::Level::Warn,
            "couldn't remember a request's Seerr request",
            &[("connection", connection.to_string())],
        );
    }
}

fn into_status(status: common::Status) -> acquisition::AcquisitionStatus {
    acquisition::AcquisitionStatus {
        upstream_ref: status.upstream_ref,
        state: into_state(status.state),
        progress: status.progress,
        downloads: status
            .downloads
            .into_iter()
            .map(|d| acquisition::Download {
                title: d.title,
                progress: d.progress,
                size_bytes: d.size_bytes,
                remaining_bytes: d.remaining_bytes,
                eta_seconds: d.eta_seconds,
                message: d.message,
                failed: d.failed,
                season: d.season,
                episode: d.episode,
            })
            .collect(),
        message: status.message,
        complete_seasons: status.complete_seasons,
        upstream_url: status.upstream_url,
    }
}

fn into_state(state: common::State) -> acquisition::AcquisitionState {
    use acquisition::AcquisitionState as A;
    use common::State as S;
    match state {
        S::Submitted => A::Submitted,
        S::Searching => A::Searching,
        S::Queued => A::Queued,
        S::Downloading => A::Downloading,
        S::Importing => A::Importing,
        S::PartiallyAvailable => A::PartiallyAvailable,
        S::Available => A::Available,
        S::AwaitingRelease => A::AwaitingRelease,
        S::PendingUpstream => A::PendingUpstream,
        S::DeclinedUpstream => A::DeclinedUpstream,
        S::Failed => A::Failed,
        S::Missing => A::Missing,
    }
}

fn work_kind(kind: ServerKind) -> WorkKind {
    match kind {
        ServerKind::Radarr => WorkKind::Movie,
        ServerKind::Sonarr => WorkKind::Series,
    }
}

fn into_options(fields: Vec<seerr::OptionField>) -> Vec<acquisition::OptionField> {
    fields
        .into_iter()
        .map(|f| acquisition::OptionField {
            key: f.key.into(),
            label: f.label.into(),
            description: f.description.map(str::to_string),
            kind: if f.multi {
                acquisition::OptionKind::MultiChoice
            } else {
                acquisition::OptionKind::Choice
            },
            // Each choice says which requests it fits.
            kinds: Vec::new(),
            depends_on: f.depends_on.map(str::to_string),
            choices: f
                .choices
                .into_iter()
                .map(|c| acquisition::OptionChoice {
                    value: c.value,
                    label: c.label,
                    detail: c.detail,
                    kinds: vec![work_kind(c.kind)],
                    quality_4k: Some(c.is_4k),
                    parent: c.parent,
                    is_default: c.is_default,
                })
                .collect(),
        })
        .collect()
}

/// The connection's default server for a kind and quality.
fn default_server(connection: &Connection, kind: ServerKind, is_4k: bool) -> Option<String> {
    let key = match (kind, is_4k) {
        (ServerKind::Radarr, false) => "default_radarr_server",
        (ServerKind::Sonarr, false) => "default_sonarr_server",
        (ServerKind::Radarr, true) => "default_radarr_4k_server",
        (ServerKind::Sonarr, true) => "default_sonarr_4k_server",
    };
    connection.text(key)
}

fn reference(upstream_ref: &str) -> Result<Ref, PluginError> {
    Ref::parse(upstream_ref)
        .ok_or_else(|| PluginError::BadInput("Not a Seerr request reference.".into()))
}

/// The seasons a submission names, for Seerr: none for a film.
fn seasons_of(media: MediaType, submission: &acquisition::AcquisitionSubmission) -> Vec<u32> {
    if media == MediaType::Tv {
        submission.seasons.clone()
    } else {
        Vec::new()
    }
}

/// How a submission goes to Seerr: its server, the profile, folder and
/// tags read against that server, and, with `with_user`, the requester's
/// Seerr user.
async fn plan(
    api: &Api,
    submission: &acquisition::AcquisitionSubmission,
    media: MediaType,
    tmdb: i64,
    target_ids: &[(IdKind, String)],
    with_user: bool,
) -> Result<RequestPlan, Error> {
    let is_4k = submission.options.quality_4k;
    let kind = media.service();
    let servers = api.servers(kind).await?;
    let chosen = chosen(&submission.options);
    let picked = chosen
        .one(seerr::SERVER)
        .filter(|raw| seerr::server_applies(&servers, raw, kind, is_4k));
    let applies = picked.is_some() || chosen.one(seerr::SERVER).is_none();
    let wanted = picked.or_else(|| default_server(&api.connection, kind, is_4k));
    let server = seerr::choose_server(&servers, wanted.as_deref(), kind, is_4k)?;
    let (profile, root, tags) = if applies {
        (
            chosen.one(seerr::PROFILE),
            chosen.one(seerr::ROOT_FOLDER),
            chosen.many(seerr::TAGS),
        )
    } else {
        (None, None, Vec::new())
    };
    let overrides = if profile.is_some() || root.is_some() || !tags.is_empty() {
        let id = seerr::details_server(&servers, server, kind, is_4k).ok_or_else(|| {
            Error::BadInput("Seerr has no default server to read the profile, folder or tags from; name a server.".into())
        })?;
        let details = api.server_details(kind, id).await?;
        seerr::overrides(&details, profile.as_deref(), root.as_deref(), &tags)?
    } else {
        seerr::Overrides::default()
    };
    let user = match &submission.requested_by {
        Some(requester) if with_user => api.user(requester).await,
        _ => None,
    };
    Ok(RequestPlan {
        media,
        tmdb_id: tmdb,
        tvdb_id: common::find_id(target_ids, IdKind::Tvdb, &["series"]),
        seasons: seasons_of(media, submission),
        is_4k,
        server,
        overrides,
        user_id: user,
    })
}

/// Make a new request in Seerr for `submission`, or find the one Seerr
/// already has for it, and remember it against the request id.
async fn request_afresh(
    api: &Api,
    submission: &acquisition::AcquisitionSubmission,
) -> Result<acquisition::AcquisitionStatus, PluginError> {
    let media = media_type(submission.target.kind)?;
    let target_ids = ids(&submission.target.external_ids);
    let tmdb = seerr::tmdb_id(media, &target_ids)?;
    let is_4k = submission.options.quality_4k;
    let mut plan = plan(api, submission, media, tmdb, &target_ids, true).await?;
    let seasons = plan.seasons.clone();
    let outcome = api.post(&mut plan).await?;
    let reference = match outcome {
        Posted::Created(id) => seerr::request_ref(id, media, tmdb, is_4k),
        Posted::Refused(message) => {
            return Err(PluginError::BadInput(format!(
                "Seerr refused the request: {message}"
            )));
        }
        other => {
            // A duplicate, nothing left to request, or an answer lost:
            // what Seerr has of the title says which request it is.
            let info = match api.media_info(media, tmdb).await {
                Ok(info) => info,
                Err(e) => {
                    return Err(match other {
                        Posted::Failed(original) => original.into(),
                        _ => e.into(),
                    });
                }
            };
            let existing = info
                .as_ref()
                .and_then(|i| seerr::existing_request(i, is_4k, &seasons, plan.user_id));
            match (existing, other) {
                (Some(id), _) => seerr::request_ref(id, media, tmdb, is_4k),
                (None, Posted::NothingToRequest(_)) => seerr::media_ref(media, tmdb, is_4k),
                (None, Posted::Duplicate(message)) => {
                    return Err(PluginError::BadInput(format!(
                        "Seerr has a request for this already but didn't say which: {message}"
                    )));
                }
                (None, Posted::Failed(e)) => return Err(e.into()),
                (None, _) => {
                    return Err(PluginError::Internal(
                        "Seerr's answer fit no request".into(),
                    ));
                }
            }
        }
    };
    let status = api.status(&reference, &seasons).await?;
    remember(
        &api.connection.id,
        &submission.request_id,
        &status.upstream_ref,
    )
    .await;
    Ok(into_status(status))
}

struct Seerr;

impl acquisition::Guest for Seerr {
    async fn describe(connection: String) -> Result<acquisition::ConnectionInfo, PluginError> {
        let api = Api::open(&connection).await?;
        let status = api.get("status").await?;
        let version = status
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string);
        let me = api.get("auth/me").await?;
        // Seerr leaves season 0 out of every request unless it's set to
        // take specials.
        let specials = api
            .get("settings/public")
            .await
            .ok()
            .and_then(|s| s.get("enableSpecialEpisodes").and_then(Value::as_bool))
            .unwrap_or(false);
        let mut servers = api.servers(ServerKind::Radarr).await?;
        servers.extend(api.servers(ServerKind::Sonarr).await?);
        let create_users = api.connection.flag("create_missing_users", false);
        let mut warnings = seerr::key_warnings(&me, create_users);
        let defaults: Vec<(ServerKind, bool, Option<String>)> = [
            (ServerKind::Radarr, false),
            (ServerKind::Sonarr, false),
            (ServerKind::Radarr, true),
            (ServerKind::Sonarr, true),
        ]
        .into_iter()
        .map(|(kind, is_4k)| (kind, is_4k, default_server(&api.connection, kind, is_4k)))
        .collect();
        warnings.extend(seerr::server_warnings(&servers, &defaults));
        let default_keys = seerr::default_servers(&servers, &defaults);
        let mut upstream = Vec::with_capacity(servers.len());
        for server in &servers {
            let details = match api.server_details(server.kind, server.id).await {
                Ok(details) => details,
                Err(e) => {
                    warnings.push(format!(
                        "Seerr couldn't read its server `{}`: {}",
                        server.name,
                        describe_error(&e.into())
                    ));
                    seerr::ServerDetails::default()
                }
            };
            upstream.push((server.clone(), details));
        }
        let has = |kind: ServerKind| servers.iter().any(|s| s.kind == kind);
        let mut capabilities = acquisition::Capabilities::CANCEL
            | acquisition::Capabilities::RETRY
            | acquisition::Capabilities::PROGRESS
            | acquisition::Capabilities::MIRROR
            | acquisition::Capabilities::APPROVALS;
        let mut kinds = Vec::new();
        if has(ServerKind::Radarr) {
            capabilities |= acquisition::Capabilities::MOVIES;
            kinds.push(WorkKind::Movie);
        }
        if has(ServerKind::Sonarr) {
            capabilities |= acquisition::Capabilities::SERIES | acquisition::Capabilities::SEASONS;
            if specials {
                capabilities |= acquisition::Capabilities::SPECIALS;
            }
            kinds.push(WorkKind::Series);
        }
        // With a 4K server beside its standard ones, Seerr takes both
        // qualities and keeps them apart.
        if servers.iter().any(|s| s.is_4k) {
            capabilities |= acquisition::Capabilities::QUALITY_4K;
        }
        Ok(acquisition::ConnectionInfo {
            service: SERVICE.into(),
            version,
            capabilities,
            kinds,
            // `seerr::tmdb_id`: Seerr keys every title by its TMDb id.
            namespaces: vec!["tmdb".into()],
            options: into_options(seerr::options(&upstream, &default_keys)),
            quality_4k: false,
            anime: false,
            warnings,
        })
    }

    async fn inspect(
        connection: String,
        target: acquisition::AcquisitionTarget,
        quality_4k: bool,
    ) -> Result<acquisition::LookupResult, PluginError> {
        let media = media_type(target.kind)?;
        let api = Api::open(&connection).await?;
        let tmdb = seerr::tmdb_id(media, &ids(&target.external_ids))?;
        let info = api.media_info(media, tmdb).await?;
        let inspection = seerr::inspect(media, tmdb, info.as_ref(), quality_4k);
        Ok(acquisition::LookupResult {
            managed: inspection.managed,
            monitored: inspection.monitored,
            // Seerr says what its media server plays, not what Radarr holds.
            has_file: false,
            upstream_ref: inspection.upstream_ref,
            complete_seasons: inspection.complete_seasons,
            monitored_seasons: inspection.monitored_seasons,
            requested: inspection.requested,
        })
    }

    async fn submit(
        connection: String,
        submission: acquisition::AcquisitionSubmission,
    ) -> Result<acquisition::AcquisitionStatus, PluginError> {
        let media = media_type(submission.target.kind)?;
        if !submission.episodes.is_empty() {
            return Err(PluginError::BadInput(
                "Seerr requests whole seasons, not single episodes.".into(),
            ));
        }
        let api = Api::open(&connection).await?;
        // What this request already became, unless Seerr has since dropped it.
        if let Some(reference) = recall(&connection, &submission.request_id).await {
            let status = api
                .status(&reference, &seasons_of(media, &submission))
                .await?;
            if status.state != common::State::Missing || reference.kind == "media" {
                return Ok(into_status(status));
            }
        }
        request_afresh(&api, &submission).await
    }

    async fn update(
        connection: String,
        change: acquisition::AcquisitionChange,
    ) -> Result<acquisition::AcquisitionStatus, PluginError> {
        let submission = &change.submission;
        let media = media_type(submission.target.kind)?;
        if !submission.episodes.is_empty() {
            return Err(PluginError::BadInput(
                "Seerr requests whole seasons, not single episodes.".into(),
            ));
        }
        let api = Api::open(&connection).await?;
        let reference = reference(&change.previous.upstream_ref)?;
        let is_4k = submission.options.quality_4k;
        let held =
            seerr::edits_in_place(&reference, is_4k) && api.request(reference.id).await?.is_some();
        if !held {
            // Seerr's edit can't change a request's quality, and a title it
            // had nothing to request for has no request to edit: withdraw
            // whatever request there is and make it again.
            if reference.kind == "request" {
                match api
                    .send("DELETE", &format!("request/{}", reference.id), None)
                    .await
                {
                    Ok(_) | Err(Error::NotFound) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            return request_afresh(&api, submission).await;
        }
        let target_ids = ids(&submission.target.external_ids);
        let tmdb = seerr::tmdb_id(media, &target_ids)?;
        let plan = plan(&api, submission, media, tmdb, &target_ids, false).await?;
        let every = if media == MediaType::Tv && plan.seasons.is_empty() {
            api.details(media, tmdb)
                .await?
                .map(|d| seerr::numbered_seasons(&d))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        api.send(
            "PUT",
            &format!("request/{}", reference.id),
            Some(&seerr::edit_body(&plan, &every)),
        )
        .await?;
        let status = api.status(&reference, &plan.seasons).await?;
        remember(&connection, &submission.request_id, &status.upstream_ref).await;
        Ok(into_status(status))
    }

    async fn status(
        connection: String,
        queries: Vec<acquisition::StatusQuery>,
    ) -> Result<Vec<acquisition::AcquisitionStatus>, PluginError> {
        let api = Api::open(&connection).await?;
        let mut out = Vec::with_capacity(queries.len());
        for query in queries {
            let status = match Ref::parse(&query.upstream_ref) {
                Some(reference) => api.status(&reference, &query.seasons).await?,
                None => seerr::missing(&query.upstream_ref),
            };
            out.push(into_status(status));
        }
        Ok(out)
    }

    async fn cancel(
        connection: String,
        query: acquisition::StatusQuery,
    ) -> Result<(), PluginError> {
        let api = Api::open(&connection).await?;
        let reference = reference(&query.upstream_ref)?;
        if reference.kind != "request" {
            // Nothing was requested; there's nothing to withdraw.
            return Ok(());
        }
        match api
            .send("DELETE", &format!("request/{}", reference.id), None)
            .await
        {
            Ok(_) | Err(Error::NotFound) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    async fn retry(
        connection: String,
        query: acquisition::StatusQuery,
    ) -> Result<acquisition::AcquisitionStatus, PluginError> {
        let api = Api::open(&connection).await?;
        let reference = reference(&query.upstream_ref)?;
        if reference.kind == "request"
            && let Some(request) = api.request(reference.id).await?
            && request.get("status").and_then(Value::as_i64) == Some(request_status::FAILED)
        {
            api.send("POST", &format!("request/{}/retry", reference.id), None)
                .await?;
        }
        Ok(into_status(api.status(&reference, &query.seasons).await?))
    }

    async fn list_requests(
        connection: String,
        since: Option<String>,
    ) -> Result<Vec<acquisition::ExternalRequest>, PluginError> {
        let api = Api::open(&connection).await?;
        let since = match since.as_deref() {
            Some(raw) => Some(common::unix_secs(raw).ok_or_else(|| {
                PluginError::BadInput(format!("`{raw}` isn't an RFC 3339 time."))
            })?),
            None => None,
        };
        let mut mirrored = Vec::new();
        for page in 0..MAX_PAGES {
            let answer = api
                .get(&format!(
                    "request?take={PAGE_SIZE}&skip={}&sort=modified&filter=all",
                    page * PAGE_SIZE
                ))
                .await?;
            let (found, more) = seerr::page_since(&answer, since);
            mirrored.extend(found);
            if !more {
                break;
            }
        }
        let mut lookups = 0;
        let mut out = Vec::with_capacity(mirrored.len());
        for request in mirrored {
            let (title, year) = if lookups < MAX_TITLE_LOOKUPS {
                lookups += 1;
                api.title(request.media, &request.ids)
                    .await
                    .unwrap_or_default()
            } else {
                (String::new(), None)
            };
            out.push(acquisition::ExternalRequest {
                upstream_ref: request.upstream_ref,
                target: acquisition::AcquisitionTarget {
                    kind: match request.media {
                        MediaType::Movie => WorkKind::Movie,
                        MediaType::Tv => WorkKind::Series,
                    },
                    external_ids: external_ids(request.ids),
                    title,
                    year,
                },
                seasons: request.seasons,
                quality_4k: request.is_4k,
                requested_by: request.requester.map(|u| acquisition::Requester {
                    user_id: u.id,
                    username: u.username,
                    name: u.name,
                    email: u.email,
                }),
                requested_at: request.requested_at,
                state: match request.state {
                    request_status::APPROVED => acquisition::UpstreamRequestState::Approved,
                    request_status::DECLINED => acquisition::UpstreamRequestState::Declined,
                    request_status::FAILED => acquisition::UpstreamRequestState::Failed,
                    request_status::COMPLETED => acquisition::UpstreamRequestState::Completed,
                    _ => acquisition::UpstreamRequestState::Pending,
                },
            });
        }
        Ok(out)
    }

    async fn decide(
        connection: String,
        upstream_ref: String,
        approve: bool,
    ) -> Result<(), PluginError> {
        let api = Api::open(&connection).await?;
        let reference = reference(&upstream_ref)?;
        if reference.kind != "request" {
            return Err(PluginError::BadInput("Not a Seerr request.".into()));
        }
        let verb = if approve { "approve" } else { "decline" };
        api.send("POST", &format!("request/{}/{verb}", reference.id), None)
            .await?;
        Ok(())
    }
}

impl background::Guest for Seerr {
    async fn run_task(
        task: String,
        _cursor: Option<String>,
        _payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        Err(background::PluginError::BadInput(format!(
            "seerr: unknown task `{task}`"
        )))
    }
}

export!(Seerr);
