// SPDX-License-Identifier: AGPL-3.0-only
//
// Radarr guest: the WIT glue, Radarr's HTTP API and host-storage. Every
// decision is in `crate::radarr` and `crate::common`.

use std::collections::HashMap;

use exports::noflex::plugin::{acquisition, background};
use noflex::plugin::{
    host_config, host_log, host_net, host_secrets,
    host_storage::{self, Operation, PutValue, Scope},
    types::{ExternalId, PluginError, WorkKind},
};
use noflex_plugin_sdk::Shared;
use serde_json::{Value, json};

use crate::{
    common::{self, Chosen, Connection, Error, IdKind, Ref},
    radarr::{self, FilmId, Movie},
};

wit_bindgen::generate!({
    path: "../../crates/noflex-plugin-wit/wit",
    world: "noflex:plugin/acquisition-plugin",
    generate_all,
});

/// Embedded plugin manifest, preserved as a custom section in the final
/// component so the host can read it without a post-build step.
#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

const SERVICE: &str = "Radarr";
const TIMEOUT_MS: u32 = 15_000;
/// How long a request id is remembered against its film: the store's
/// longest TTL. A request older than that is long settled.
const REMEMBER_SECS: u32 = 365 * 24 * 60 * 60;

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
    host_log::log(level, "radarr", message, &fields);
}

/// One connection's Radarr, ready to call.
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
                            "The Radarr connection `{}` has no API key; set one in its settings.",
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

    async fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Error> {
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
                "Couldn't reach Radarr at {}: {}",
                self.site(),
                describe_error(&e)
            ))
        })?;
        let retry_after = response
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
            .and_then(|(_, v)| v.trim().parse().ok());
        if matches!(response.status, 401 | 403) {
            // A rotated key reloads the plugin, but drop it anyway so a
            // retry rereads it.
            KEYS.with(|keys| keys.remove(&self.connection.id));
        }
        common::check_status(SERVICE, response.status, retry_after, &response.body)?;
        if response.body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&response.body).map_err(|e| {
            Error::Internal(format!("Radarr answered {path} with unreadable JSON: {e}"))
        })
    }

    async fn get(&self, path: &str) -> Result<Value, Error> {
        self.send("GET", path, None).await
    }

    async fn command(&self, body: Value) -> Result<(), Error> {
        self.send("POST", "command", Some(&body)).await.map(|_| ())
    }

    /// The film Radarr has under `tmdb_id`, raw.
    async fn find(&self, tmdb_id: i64) -> Result<Option<Value>, Error> {
        let list = self.get(&format!("movie?tmdbId={tmdb_id}")).await?;
        Ok(radarr::existing(&list, tmdb_id))
    }

    /// The film a ref names, raw: by its Radarr id, else (deleted and
    /// re-added since) by its TMDb id. `None` when Radarr has neither.
    async fn movie(&self, reference: &Ref) -> Result<Option<Value>, Error> {
        match self.get(&format!("movie/{}", reference.id)).await {
            Ok(movie) => return Ok(Some(movie)),
            Err(Error::NotFound) => {}
            Err(e) => return Err(e),
        }
        match reference.attr("tmdb").and_then(|t| t.parse().ok()) {
            Some(tmdb) => self.find(tmdb).await,
            None => Ok(None),
        }
    }

    /// The TMDb id of the film a request names.
    async fn tmdb_id(&self, ids: &[(IdKind, String)]) -> Result<i64, Error> {
        match radarr::film_id(ids)? {
            FilmId::Tmdb(id) => Ok(id),
            FilmId::Imdb(imdb) => {
                let lookup = self
                    .get(&format!(
                        "movie/lookup/imdb?imdbId={}",
                        common::encode(&imdb)
                    ))
                    .await?;
                radarr::looked_up_tmdb(&lookup)
                    .ok_or_else(|| Error::BadInput(format!("Radarr couldn't find {imdb} on TMDb.")))
            }
        }
    }

    /// A film's status, with its queue from `queue` when the caller already
    /// has the whole queue.
    async fn status(
        &self,
        movie: &Value,
        queue: Option<&Value>,
        redownloads: &mut Option<bool>,
    ) -> Result<common::Status, Error> {
        let parsed = Movie::read(movie)
            .ok_or_else(|| Error::Internal("Radarr answered a film without an id".into()))?;
        let items = match queue {
            Some(queue) => radarr::queue_for(queue, parsed.id),
            None => {
                let queue = self
                    .get(&format!(
                        "queue/details?movieId={}&includeMovie=false",
                        parsed.id
                    ))
                    .await?;
                radarr::queue_for(&queue, parsed.id)
            }
        };
        let downloads = common::downloads(&items);
        let redownload = if radarr::needs_redownload_setting(&downloads) {
            match redownloads {
                Some(r) => *r,
                None => {
                    let r = common::redownloads_failed(&self.get("config/downloadclient").await?);
                    *redownloads = Some(r);
                    r
                }
            }
        } else {
            true
        };
        Ok(radarr::status(self.site(), &parsed, downloads, redownload))
    }

    /// Adopt a film Radarr has: monitor it if it isn't, then search.
    async fn adopt(&self, movie: Value, search: bool) -> Result<Value, Error> {
        let adoption = radarr::adopt(&movie, search);
        let id = movie.get("id").and_then(Value::as_i64).unwrap_or(0);
        let movie = match adoption.put {
            Some(put) => {
                let saved = self.send("PUT", &format!("movie/{id}"), Some(&put)).await?;
                if saved.is_object() { saved } else { put }
            }
            None => movie,
        };
        if adoption.search {
            self.command(json!({ "name": "MoviesSearch", "movieIds": [id] }))
                .await?;
        }
        Ok(movie)
    }

    /// What an update changes of the film's profile, folder and tags,
    /// reading Radarr's lists only when the request changed one.
    async fn amendment(&self, before: &Chosen, after: &Chosen) -> Result<common::Amendment, Error> {
        let default_profile = self.connection.text("default_profile");
        let default_root = self.connection.text("default_root_folder");
        let default_tags = self.connection.list("default_tags");
        let (before_profile, profile) = (before.one(common::PROFILE), after.one(common::PROFILE));
        let (before_root, root) = (
            before.one(common::ROOT_FOLDER),
            after.one(common::ROOT_FOLDER),
        );
        let (before_tags, option_tags) = (before.many(common::TAGS), after.many(common::TAGS));
        let mut input = common::AmendmentInput {
            service: SERVICE,
            profiles: &[],
            folders: &[],
            tags: &[],
            before_profile: before_profile.as_deref(),
            profile: profile.as_deref(),
            default_profile: default_profile.as_deref(),
            before_root: before_root.as_deref(),
            root: root.as_deref(),
            default_root: default_root.as_deref(),
            before_tags: &before_tags,
            option_tags: &option_tags,
            default_tags: &default_tags,
        };
        if !input.changes() {
            return Ok(common::Amendment::default());
        }
        let profiles = common::profile_choices(&self.get("qualityprofile").await?);
        let folders = common::root_choices(&self.get("rootfolder").await?);
        let tags = common::tag_choices(&self.get("tag").await?);
        input.profiles = &profiles;
        input.folders = &folders;
        input.tags = &tags;
        common::amendment(input)
    }

    /// Add a film Radarr doesn't have.
    async fn add(&self, tmdb_id: i64, chosen: &Chosen, search: bool) -> Result<Value, Error> {
        let profiles = common::profile_choices(&self.get("qualityprofile").await?);
        let folders = common::root_choices(&self.get("rootfolder").await?);
        let tags = common::tag_choices(&self.get("tag").await?);
        let default_tags = self.connection.list("default_tags");
        let option_tags = chosen.many(common::TAGS);
        let placement = common::placement(common::PlacementInput {
            service: SERVICE,
            profiles: &profiles,
            folders: &folders,
            tags: &tags,
            option_profile: chosen.one(common::PROFILE).as_deref(),
            default_profile: self.connection.text("default_profile").as_deref(),
            option_root: chosen.one(common::ROOT_FOLDER).as_deref(),
            default_root: self.connection.text("default_root_folder").as_deref(),
            option_tags: &option_tags,
            default_tags: &default_tags,
        })?;
        let availability = radarr::minimum_availability(
            chosen.one(radarr::MINIMUM_AVAILABILITY).as_deref(),
            self.connection.text("minimum_availability").as_deref(),
        )?;
        let lookup = match self
            .get(&format!("movie/lookup/tmdb?tmdbId={tmdb_id}"))
            .await
        {
            Err(Error::NotFound) => {
                return Err(Error::BadInput(format!(
                    "Radarr can't find TMDb film {tmdb_id}."
                )));
            }
            other => other?,
        };
        let body = radarr::new_movie(&lookup, &placement, &availability, search)?;
        let posted = self.send("POST", "movie", Some(&body)).await;
        if let Ok(created) = &posted
            && Movie::read(created).is_some()
        {
            log(
                host_log::Level::Info,
                "added a film",
                &[
                    ("connection", self.connection.id.clone()),
                    ("tmdb", tmdb_id.to_string()),
                ],
            );
            return Ok(created.clone());
        }
        // Someone may have added it meanwhile, or the POST worked and its
        // answer was lost: either way the film is there to adopt.
        if let Some(found) = self.find(tmdb_id).await? {
            return self.adopt(found, search).await;
        }
        match posted {
            Err(e) => Err(e),
            Ok(_) => Err(Error::Internal(
                "Radarr accepted the film but didn't answer with it".into(),
            )),
        }
    }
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

fn ids(external: &[ExternalId]) -> Vec<(IdKind, String)> {
    external
        .iter()
        .map(|id| (IdKind::of(&id.namespace), id.value.clone()))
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
        // Only a shortcut is lost: the next submit finds the film by its id.
        log(
            host_log::Level::Warn,
            "couldn't remember a request's film",
            &[("connection", connection.to_string())],
        );
    }
}

fn check_quality(api: &Api, wants_4k: bool) -> Result<(), Error> {
    let is_4k = api.connection.flag("quality_4k", false);
    match (wants_4k, is_4k) {
        (true, false) => Err(Error::BadInput(format!(
            "The Radarr connection `{}` isn't a 4K server; send 4K requests to one that is.",
            api.connection.name
        ))),
        (false, true) => Err(Error::BadInput(format!(
            "The Radarr connection `{}` is a 4K server; send it only 4K requests.",
            api.connection.name
        ))),
        _ => Ok(()),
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
        S::Failed => A::Failed,
        S::Missing => A::Missing,
    }
}

fn into_options(fields: Vec<common::OptionField>) -> Vec<acquisition::OptionField> {
    fields
        .into_iter()
        .map(|f| acquisition::OptionField {
            key: f.key.into(),
            label: f.label.into(),
            description: f.description.map(str::to_string),
            kind: match f.kind {
                common::OptionKind::Choice => acquisition::OptionKind::Choice,
                common::OptionKind::MultiChoice => acquisition::OptionKind::MultiChoice,
            },
            kinds: vec![WorkKind::Movie],
            depends_on: None,
            choices: f
                .choices
                .into_iter()
                .map(|c| acquisition::OptionChoice {
                    value: c.value,
                    label: c.label,
                    detail: c.detail,
                    kinds: Vec::new(),
                    quality_4k: None,
                    parent: None,
                    is_default: c.is_default,
                })
                .collect(),
        })
        .collect()
}

/// Hand a request to Radarr: adopt the film it already has, or add it.
async fn submit(
    connection: &str,
    submission: &acquisition::AcquisitionSubmission,
) -> Result<acquisition::AcquisitionStatus, Error> {
    if submission.target.kind != WorkKind::Movie {
        return Err(Error::BadInput("Radarr only takes films.".into()));
    }
    let api = Api::open(connection).await?;
    check_quality(&api, submission.options.quality_4k)?;
    let search = submission
        .options
        .search_now
        .unwrap_or_else(|| api.connection.flag("search_on_add", true));
    let tmdb_id = api.tmdb_id(&ids(&submission.target.external_ids)).await?;

    // The film this request already added, if it's still the same film.
    let mut movie = None;
    if let Some(reference) = recall(connection, &submission.request_id).await
        && let Some(found) = api.movie(&reference).await?
        && found.get("tmdbId").and_then(Value::as_i64) == Some(tmdb_id)
    {
        movie = Some(found);
    }
    if movie.is_none() {
        movie = api.find(tmdb_id).await?;
    }
    let movie = match movie {
        Some(existing) => api.adopt(existing, search).await?,
        None => {
            api.add(tmdb_id, &chosen(&submission.options), search)
                .await?
        }
    };
    let status = api.status(&movie, None, &mut None).await?;
    remember(connection, &submission.request_id, &status.upstream_ref).await;
    Ok(into_status(status))
}

struct Radarr;

impl acquisition::Guest for Radarr {
    async fn describe(connection: String) -> Result<acquisition::ConnectionInfo, PluginError> {
        let api = Api::open(&connection).await?;
        // Status first: it says whether this is Radarr at all.
        let system = api.get("system/status").await?;
        common::check_app(&system, SERVICE)?;
        let profiles = api.get("qualityprofile").await?;
        let folders = api.get("rootfolder").await?;
        let tags = api.get("tag").await?;
        let defaults = radarr::Defaults {
            profile: api.connection.text("default_profile"),
            root_folder: api.connection.text("default_root_folder"),
            tags: api.connection.list("default_tags"),
            minimum_availability: api.connection.text("minimum_availability"),
        };
        let described = radarr::describe(&system, &profiles, &folders, &tags, &defaults)?;
        let mut capabilities = acquisition::Capabilities::MOVIES
            | acquisition::Capabilities::CANCEL
            | acquisition::Capabilities::RETRY
            | acquisition::Capabilities::PROGRESS
            | acquisition::Capabilities::MONITOR_FUTURE;
        if api.connection.flag("quality_4k", false) {
            capabilities |= acquisition::Capabilities::QUALITY_4K;
        }
        Ok(acquisition::ConnectionInfo {
            service: SERVICE.into(),
            version: described.version,
            capabilities,
            kinds: vec![WorkKind::Movie],
            // `film_id`'s order: TMDb, else a lookup by IMDb.
            namespaces: vec!["tmdb".into(), "imdb".into()],
            options: into_options(described.options),
            quality_4k: api.connection.flag("quality_4k", false),
            anime: false,
            warnings: described.warnings,
        })
    }

    async fn inspect(
        connection: String,
        target: acquisition::AcquisitionTarget,
        _quality_4k: bool,
    ) -> Result<acquisition::LookupResult, PluginError> {
        if target.kind != WorkKind::Movie {
            return Err(PluginError::BadInput("Radarr only has films.".into()));
        }
        let api = Api::open(&connection).await?;
        let unmanaged = acquisition::LookupResult {
            managed: false,
            monitored: false,
            has_file: false,
            upstream_ref: None,
            complete_seasons: Vec::new(),
            monitored_seasons: Vec::new(),
            requested: false,
        };
        let tmdb_id = match api.tmdb_id(&ids(&target.external_ids)).await {
            Ok(id) => id,
            Err(Error::NotFound) => return Ok(unmanaged),
            Err(e) => return Err(e.into()),
        };
        let Some(movie) = api.find(tmdb_id).await?.as_ref().and_then(Movie::read) else {
            return Ok(unmanaged);
        };
        Ok(acquisition::LookupResult {
            managed: true,
            monitored: movie.monitored,
            has_file: movie.has_file,
            upstream_ref: Some(movie.reference().to_string()),
            complete_seasons: Vec::new(),
            monitored_seasons: Vec::new(),
            requested: false,
        })
    }

    async fn submit(
        connection: String,
        submission: acquisition::AcquisitionSubmission,
    ) -> Result<acquisition::AcquisitionStatus, PluginError> {
        Ok(submit(&connection, &submission).await?)
    }

    async fn update(
        connection: String,
        change: acquisition::AcquisitionChange,
    ) -> Result<acquisition::AcquisitionStatus, PluginError> {
        let submission = &change.submission;
        if submission.target.kind != WorkKind::Movie {
            return Err(PluginError::BadInput("Radarr only takes films.".into()));
        }
        let api = Api::open(&connection).await?;
        check_quality(&api, submission.options.quality_4k)?;
        let reference = Ref::parse(&change.previous.upstream_ref)
            .ok_or_else(|| PluginError::BadInput("Not a Radarr film reference.".into()))?;
        let Some(movie) = api.movie(&reference).await? else {
            // Deleted in Radarr since: hand it over afresh.
            return Ok(submit(&connection, submission).await?);
        };
        let before = chosen(&change.previous_options);
        let after = chosen(&submission.options);
        let amendment = api.amendment(&before, &after).await?;
        let wanted = after.one(radarr::MINIMUM_AVAILABILITY);
        let availability = if before.one(radarr::MINIMUM_AVAILABILITY) == wanted {
            None
        } else {
            Some(radarr::minimum_availability(
                wanted.as_deref(),
                api.connection.text("minimum_availability").as_deref(),
            )?)
        };
        let id = movie
            .get("id")
            .and_then(Value::as_i64)
            .unwrap_or(reference.id);
        let movie = match radarr::revise(&movie, &amendment, availability.as_deref()) {
            Some((put, moved)) => {
                let saved = api
                    .send("PUT", &format!("movie/{id}?moveFiles={moved}"), Some(&put))
                    .await?;
                if saved.is_object() { saved } else { put }
            }
            None => movie,
        };
        let status = api.status(&movie, None, &mut None).await?;
        remember(&connection, &submission.request_id, &status.upstream_ref).await;
        Ok(into_status(status))
    }

    async fn status(
        connection: String,
        queries: Vec<acquisition::StatusQuery>,
    ) -> Result<Vec<acquisition::AcquisitionStatus>, PluginError> {
        let api = Api::open(&connection).await?;
        // One queue read serves every film when there are several.
        let queue = if queries.len() > 1 {
            Some(api.get("queue/details?includeMovie=false").await?)
        } else {
            None
        };
        let mut redownloads = None;
        let mut out = Vec::with_capacity(queries.len());
        for query in queries {
            let Some(reference) = Ref::parse(&query.upstream_ref) else {
                out.push(into_status(radarr::missing(&query.upstream_ref)));
                continue;
            };
            let status = match api.movie(&reference).await? {
                Some(movie) => api.status(&movie, queue.as_ref(), &mut redownloads).await?,
                None => radarr::missing(&query.upstream_ref),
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
        let reference = Ref::parse(&query.upstream_ref)
            .ok_or_else(|| PluginError::BadInput("Not a Radarr film reference.".into()))?;
        let Some(movie) = api.movie(&reference).await? else {
            return Ok(());
        };
        if let Some(put) = radarr::unmonitor(&movie) {
            let id = movie
                .get("id")
                .and_then(Value::as_i64)
                .unwrap_or(reference.id);
            api.send("PUT", &format!("movie/{id}"), Some(&put)).await?;
        }
        Ok(())
    }

    async fn retry(
        connection: String,
        query: acquisition::StatusQuery,
    ) -> Result<acquisition::AcquisitionStatus, PluginError> {
        let api = Api::open(&connection).await?;
        let reference = Ref::parse(&query.upstream_ref)
            .ok_or_else(|| PluginError::BadInput("Not a Radarr film reference.".into()))?;
        let Some(movie) = api.movie(&reference).await? else {
            return Ok(into_status(radarr::missing(&query.upstream_ref)));
        };
        if let Some(parsed) = Movie::read(&movie)
            && !parsed.has_file
        {
            api.command(json!({ "name": "MoviesSearch", "movieIds": [parsed.id] }))
                .await?;
        }
        Ok(into_status(api.status(&movie, None, &mut None).await?))
    }

    async fn list_requests(
        _connection: String,
        _since: Option<String>,
    ) -> Result<Vec<acquisition::ExternalRequest>, PluginError> {
        Ok(Vec::new())
    }

    async fn decide(
        _connection: String,
        _upstream_ref: String,
        _approve: bool,
    ) -> Result<(), PluginError> {
        Err(PluginError::BadInput(
            "Radarr has no requests of its own to approve or decline.".into(),
        ))
    }
}

impl background::Guest for Radarr {
    async fn run_task(
        task: String,
        _cursor: Option<String>,
        _payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        Err(background::PluginError::BadInput(format!(
            "radarr: unknown task `{task}`"
        )))
    }
}

export!(Radarr);
