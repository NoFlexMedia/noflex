// SPDX-License-Identifier: AGPL-3.0-only
//
// Sonarr guest: the WIT glue, Sonarr's HTTP API and host-storage. Every
// decision is in `crate::sonarr` and `crate::common`.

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
    sonarr::{self, AddPlan, Series, SeriesId, Want},
};

// WASI 0.3's monotonic clock lets a submit wait for Sonarr to load a new
// series' episodes without blocking the instance's other calls.
wit_bindgen::generate!({
    inline: r#"
        package noflex:sonarr;

        world sonarr {
            include noflex:plugin/acquisition-plugin@0.1.0;
            import wasi:clocks/monotonic-clock@0.3.0;
        }
    "#,
    path: "../../crates/noflex-plugin-wit/wit",
    world: "noflex:sonarr/sonarr",
    generate_all,
});

/// Embedded plugin manifest, preserved as a custom section in the final
/// component so the host can read it without a post-build step.
#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

const SERVICE: &str = "Sonarr";
const TIMEOUT_MS: u32 = 15_000;
/// How long a request id is remembered against its series: the store's
/// longest TTL. A request older than that is long settled.
const REMEMBER_SECS: u32 = 365 * 24 * 60 * 60;

/// API keys by connection id, read once: every secret read is audit-logged,
/// and a changed key reloads the plugin.
static KEYS: Shared<HashMap<String, String>> = Shared::new(HashMap::new);
/// Sonarr's major version by connection id: 3 and 4 add series differently.
static VERSIONS: Shared<HashMap<String, u32>> = Shared::new(HashMap::new);
/// How long a submit waits for a new series' episodes: 5 × 2 s keeps the
/// call well inside its 30 s deadline.
const EPISODE_WAITS: u32 = 5;
const EPISODE_WAIT_NANOS: u64 = 2_000_000_000;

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
    host_log::log(level, "sonarr", message, &fields);
}

/// One connection's Sonarr, ready to call.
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
                            "The Sonarr connection `{}` has no API key; set one in its settings.",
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
                "Couldn't reach Sonarr at {}: {}",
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
            Error::Internal(format!("Sonarr answered {path} with unreadable JSON: {e}"))
        })
    }

    async fn get(&self, path: &str) -> Result<Value, Error> {
        self.send("GET", path, None).await
    }

    async fn command(&self, body: Value) -> Result<(), Error> {
        self.send("POST", "command", Some(&body)).await.map(|_| ())
    }

    /// The series Sonarr has under `tvdb_id`, raw.
    async fn find(&self, tvdb_id: i64) -> Result<Option<Value>, Error> {
        let list = self.get(&format!("series?tvdbId={tvdb_id}")).await?;
        Ok(sonarr::existing(&list, tvdb_id))
    }

    /// The series a ref names, raw: by its Sonarr id, else (deleted and
    /// re-added since) by its TheTVDB id. `None` when Sonarr has neither.
    async fn series(&self, reference: &Ref) -> Result<Option<Value>, Error> {
        match self.get(&format!("series/{}", reference.id)).await {
            Ok(series) => return Ok(Some(series)),
            Err(Error::NotFound) => {}
            Err(e) => return Err(e),
        }
        match reference.attr("tvdb").and_then(|t| t.parse().ok()) {
            Some(tvdb) => self.find(tvdb).await,
            None => Ok(None),
        }
    }

    /// The TheTVDB id of the series a request names, looking it up by its
    /// IMDb or TMDb id when it has no TheTVDB one.
    async fn tvdb_id(&self, ids: &[(IdKind, String)]) -> Result<i64, Error> {
        match sonarr::series_id(ids)? {
            SeriesId::Tvdb(id) => Ok(id),
            SeriesId::Lookup { term, field, value } => {
                let results = self
                    .get(&format!("series/lookup?term={}", common::encode(&term)))
                    .await?;
                sonarr::looked_up_tvdb(&results, field, &value).ok_or_else(|| {
                    Error::BadInput(format!(
                        "Sonarr couldn't find this title by `{term}`; it needs the series' TheTVDB id."
                    ))
                })
            }
        }
    }

    async fn episodes(&self, series_id: i64) -> Result<Vec<sonarr::Episode>, Error> {
        Ok(sonarr::episodes(
            &self.get(&format!("episode?seriesId={series_id}")).await?,
        ))
    }

    async fn set_monitored(&self, episode_ids: Vec<i64>, monitored: bool) -> Result<(), Error> {
        if episode_ids.is_empty() {
            return Ok(());
        }
        self.send(
            "PUT",
            "episode/monitor",
            Some(&json!({ "episodeIds": episode_ids, "monitored": monitored })),
        )
        .await
        .map(|_| ())
    }

    /// The major version of this Sonarr, read once per connection.
    async fn major_version(&self) -> Result<u32, Error> {
        if let Some(major) = VERSIONS.with(|v| v.get(&self.connection.id).copied()) {
            return Ok(major);
        }
        let system = self.get("system/status").await?;
        let version = common::check_app(&system, SERVICE)?;
        let major = sonarr::major_version(version.as_deref());
        VERSIONS.with(|v| v.insert(self.connection.id.clone(), major));
        Ok(major)
    }

    /// A request's status, with its queue from `queue` when the caller
    /// already has the whole queue.
    async fn status(
        &self,
        series: &Value,
        want: &Want,
        queue: Option<&Value>,
        redownloads: &mut Option<bool>,
    ) -> Result<common::Status, Error> {
        let parsed = Series::read(series)
            .ok_or_else(|| Error::Internal("Sonarr answered a series without an id".into()))?;
        let items = match queue {
            Some(queue) => sonarr::queue_for(queue, parsed.id, want),
            None => {
                let queue = self
                    .get(&format!(
                        "queue/details?seriesId={}&includeEpisode=true",
                        parsed.id
                    ))
                    .await?;
                sonarr::queue_for(&queue, parsed.id, want)
            }
        };
        let downloads = common::downloads(&items);
        let redownload = if sonarr::needs_redownload_setting(&downloads) {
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
        let episodes = if want.episodes.is_empty() {
            None
        } else {
            Some(self.episodes(parsed.id).await?)
        };
        sonarr::status(
            self.site(),
            series,
            episodes.as_deref(),
            want,
            downloads,
            redownload,
            now(),
        )
    }

    /// Adopt a series Sonarr has: monitor it and the requested seasons and
    /// episodes, then search for what's missing of them.
    async fn adopt(
        &self,
        series: Value,
        want: &Want,
        monitor_future: bool,
        search: bool,
    ) -> Result<Value, Error> {
        let id = series.get("id").and_then(Value::as_i64).unwrap_or(0);
        let adoption = sonarr::adopt(&series, want, monitor_future);
        if !adoption.unknown_seasons.is_empty()
            && adoption.unknown_seasons.len() == want.seasons.len()
            && want.episodes.is_empty()
        {
            return Err(Error::BadInput(format!(
                "Sonarr knows no season {} of this series.",
                adoption
                    .unknown_seasons
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        let saved = match adoption.put {
            Some(put) => {
                let saved = self
                    .send("PUT", &format!("series/{id}"), Some(&put))
                    .await?;
                if saved.is_object() { saved } else { put }
            }
            None => series.clone(),
        };
        let episodes = self.episodes(id).await?;
        self.set_monitored(sonarr::to_monitor(&episodes, want), true)
            .await?;
        if search {
            // The statistics of the series as it was read: monitoring doesn't
            // change which seasons have their files.
            for command in sonarr::searches(id, &series, &episodes, want) {
                self.command(command).await?;
            }
        }
        Ok(saved)
    }

    /// What an update changes of the series' profile, folder and tags,
    /// reading Sonarr's lists only when the request changed one.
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

    /// Add a series Sonarr doesn't have.
    async fn add(
        &self,
        tvdb_id: i64,
        want: &Want,
        options: &acquisition::AcquisitionOptions,
        search: bool,
    ) -> Result<Value, Error> {
        let major = self.major_version().await?;
        let profiles = common::profile_choices(&self.get("qualityprofile").await?);
        let folders = common::root_choices(&self.get("rootfolder").await?);
        let tags = common::tag_choices(&self.get("tag").await?);
        let default_tags = self.connection.list("default_tags");
        let chosen = chosen(options);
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
        let series_type = sonarr::series_type(
            sonarr::requested_series_type(
                chosen.one(sonarr::SERIES_TYPE).as_deref(),
                options.anime,
            ),
            self.connection.flag("anime", false),
            self.connection.text("series_type").as_deref(),
        )?;
        let language_profile = if major <= 3 {
            let languages = self.get("languageprofile").await?;
            Some(sonarr::language_profile(&languages).ok_or_else(|| {
                Error::Unavailable(
                    "Sonarr 3 has no language profile, so it can't add series.".into(),
                )
            })?)
        } else {
            None
        };
        let monitor_new = options
            .monitor_future
            .unwrap_or_else(|| want.whole() && self.connection.flag("monitor_new_seasons", true));
        let plan = AddPlan {
            placement,
            series_type,
            season_folder: self.connection.flag("season_folders", true),
            language_profile,
            monitor_new,
            search,
        };
        let results = self
            .get(&format!("series/lookup?term=tvdb:{tvdb_id}"))
            .await?;
        let lookup = sonarr::lookup_item(&results, tvdb_id).ok_or_else(|| {
            Error::BadInput(format!("Sonarr can't find TheTVDB series {tvdb_id}."))
        })?;
        let body = sonarr::new_series(&lookup, &plan, want)?;
        let posted = self.send("POST", "series", Some(&body)).await;
        let series = match &posted {
            Ok(created) if Series::read(created).is_some() => {
                log(
                    host_log::Level::Info,
                    "added a series",
                    &[
                        ("connection", self.connection.id.clone()),
                        ("tvdb", tvdb_id.to_string()),
                    ],
                );
                created.clone()
            }
            _ => {
                // Someone may have added it meanwhile, or the POST worked and
                // its answer was lost: either way it's there to adopt.
                if let Some(found) = self.find(tvdb_id).await? {
                    return self
                        .adopt(found, want, options.monitor_future.unwrap_or(false), search)
                        .await;
                }
                return match posted {
                    Err(e) => Err(e),
                    Ok(_) => Err(Error::Internal(
                        "Sonarr accepted the series but didn't answer with it".into(),
                    )),
                };
            }
        };
        if want.episodes.is_empty() {
            return Ok(series);
        }
        // Sonarr loads a new series' episodes in the background; single
        // episodes can only be monitored once they're there.
        let id = series.get("id").and_then(Value::as_i64).unwrap_or(0);
        let mut episodes = self.episodes(id).await?;
        for _ in 0..EPISODE_WAITS {
            if sonarr::unloaded(&episodes, want).is_empty() {
                break;
            }
            wasi::clocks::monotonic_clock::wait_for(EPISODE_WAIT_NANOS).await;
            episodes = self.episodes(id).await?;
        }
        if !sonarr::unloaded(&episodes, want).is_empty() {
            // Unremembered, so the host's retry adopts the series and
            // monitors and searches the episodes then.
            return Err(Error::Unavailable(
                "Sonarr added the series but is still loading its episodes; try again in a minute."
                    .into(),
            ));
        }
        self.set_monitored(sonarr::to_monitor(&episodes, want), true)
            .await?;
        if search {
            // The add already searches the seasons it monitored.
            let episodes_only = Want {
                seasons: Vec::new(),
                episodes: want
                    .episodes
                    .iter()
                    .copied()
                    .filter(|(s, _)| !want.seasons.contains(s))
                    .collect(),
            };
            for command in sonarr::searches(id, &series, &episodes, &episodes_only) {
                self.command(command).await?;
            }
        }
        Ok(series)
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
        // Only a shortcut is lost: the next submit finds the series by its id.
        log(
            host_log::Level::Warn,
            "couldn't remember a request's series",
            &[("connection", connection.to_string())],
        );
    }
}

fn check_quality(api: &Api, wants_4k: bool) -> Result<(), Error> {
    let is_4k = api.connection.flag("quality_4k", false);
    match (wants_4k, is_4k) {
        (true, false) => Err(Error::BadInput(format!(
            "The Sonarr connection `{}` isn't a 4K server; send 4K requests to one that is.",
            api.connection.name
        ))),
        (false, true) => Err(Error::BadInput(format!(
            "The Sonarr connection `{}` is a 4K server; send it only 4K requests.",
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
            kinds: vec![WorkKind::Series],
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

/// Unix seconds now, for whether an episode has aired.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn want_of(submission: &acquisition::AcquisitionSubmission) -> Want {
    Want {
        seasons: submission.seasons.clone(),
        episodes: submission
            .episodes
            .iter()
            .map(|e| (e.season, e.episode))
            .collect(),
    }
}

/// What a query asks about: its seasons, and its episodes, or those its
/// reference recorded when the host sends none.
fn want_of_query(query: &acquisition::StatusQuery, reference: &Ref) -> Want {
    let mut want = Want::of_query(&query.seasons, reference);
    if !query.episodes.is_empty() {
        want.episodes = query
            .episodes
            .iter()
            .map(|e| (e.season, e.episode))
            .collect();
    }
    want
}

fn reference(query: &acquisition::StatusQuery) -> Result<Ref, PluginError> {
    Ref::parse(&query.upstream_ref)
        .ok_or_else(|| PluginError::BadInput("Not a Sonarr series reference.".into()))
}

/// Hand a request to Sonarr: adopt the series it already has, or add it.
async fn submit(
    connection: &str,
    submission: &acquisition::AcquisitionSubmission,
) -> Result<acquisition::AcquisitionStatus, Error> {
    if submission.target.kind != WorkKind::Series {
        return Err(Error::BadInput("Sonarr only takes series.".into()));
    }
    let api = Api::open(connection).await?;
    check_quality(&api, submission.options.quality_4k)?;
    let want = want_of(submission);
    let search = submission
        .options
        .search_now
        .unwrap_or_else(|| api.connection.flag("search_on_add", true));
    let tvdb_id = api.tvdb_id(&ids(&submission.target.external_ids)).await?;

    // The series this request already added, if it's still the same
    // series. A repeat has searched once already.
    let remembered = recall(connection, &submission.request_id).await;
    let mut series = None;
    if let Some(reference) = &remembered
        && let Some(found) = api.series(reference).await?
        && found.get("tvdbId").and_then(Value::as_i64) == Some(tvdb_id)
    {
        series = Some(found);
    }
    if series.is_none() {
        series = api.find(tvdb_id).await?;
    }
    // Left unset, an existing series' monitoring of new seasons stays.
    let monitor_future = submission.options.monitor_future.unwrap_or(false);
    let series = match series {
        Some(existing) => {
            api.adopt(
                existing,
                &want,
                monitor_future,
                search && remembered.is_none(),
            )
            .await?
        }
        None => api.add(tvdb_id, &want, &submission.options, search).await?,
    };
    let status = api.status(&series, &want, None, &mut None).await?;
    remember(connection, &submission.request_id, &status.upstream_ref).await;
    Ok(into_status(status))
}

struct Sonarr;

impl acquisition::Guest for Sonarr {
    async fn describe(connection: String) -> Result<acquisition::ConnectionInfo, PluginError> {
        let api = Api::open(&connection).await?;
        // Status first: it says whether this is Sonarr at all.
        let system = api.get("system/status").await?;
        let version = common::check_app(&system, SERVICE)?;
        let major = sonarr::major_version(version.as_deref());
        VERSIONS.with(|v| v.insert(connection.clone(), major));
        let profiles = api.get("qualityprofile").await?;
        let folders = api.get("rootfolder").await?;
        let tags = api.get("tag").await?;
        let languages = if major <= 3 {
            Some(api.get("languageprofile").await?)
        } else {
            None
        };
        let defaults = sonarr::Defaults {
            profile: api.connection.text("default_profile"),
            root_folder: api.connection.text("default_root_folder"),
            tags: api.connection.list("default_tags"),
            series_type: api.connection.text("series_type"),
            anime: api.connection.flag("anime", false),
        };
        let described = sonarr::describe(
            &system,
            &profiles,
            &folders,
            &tags,
            languages.as_ref(),
            &defaults,
        )?;
        let mut capabilities = acquisition::Capabilities::SERIES
            | acquisition::Capabilities::SEASONS
            | acquisition::Capabilities::EPISODES
            | acquisition::Capabilities::SPECIALS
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
            kinds: vec![WorkKind::Series],
            // `series_id`'s order: TheTVDB, else a lookup by IMDb or TMDb.
            namespaces: vec!["tvdb".into(), "imdb".into(), "tmdb".into()],
            options: into_options(described.options),
            quality_4k: api.connection.flag("quality_4k", false),
            anime: api.connection.flag("anime", false),
            warnings: described.warnings,
        })
    }

    async fn inspect(
        connection: String,
        target: acquisition::AcquisitionTarget,
        _quality_4k: bool,
    ) -> Result<acquisition::LookupResult, PluginError> {
        if target.kind != WorkKind::Series {
            return Err(PluginError::BadInput("Sonarr only has series.".into()));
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
        let tvdb_id = match api.tvdb_id(&ids(&target.external_ids)).await {
            Ok(id) => id,
            Err(Error::NotFound) => return Ok(unmanaged),
            Err(e) => return Err(e.into()),
        };
        let Some(series) = api.find(tvdb_id).await? else {
            return Ok(unmanaged);
        };
        let Some(parsed) = Series::read(&series) else {
            return Ok(unmanaged);
        };
        Ok(acquisition::LookupResult {
            managed: true,
            monitored: parsed.monitored,
            has_file: false,
            upstream_ref: Some(parsed.reference(&Want::default()).to_string()),
            complete_seasons: sonarr::complete_seasons(&series),
            monitored_seasons: sonarr::monitored_seasons(&series),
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
        if submission.target.kind != WorkKind::Series {
            return Err(PluginError::BadInput("Sonarr only takes series.".into()));
        }
        let api = Api::open(&connection).await?;
        check_quality(&api, submission.options.quality_4k)?;
        let reference = reference(&change.previous)?;
        let Some(series) = api.series(&reference).await? else {
            // Deleted in Sonarr since: hand it over afresh.
            return Ok(submit(&connection, submission).await?);
        };
        let before = want_of_query(&change.previous, &reference);
        let after = want_of(submission);
        let old = &change.previous_options;
        let new = &submission.options;
        let (old_chosen, new_chosen) = (chosen(old), chosen(new));
        let old_type = old_chosen.one(sonarr::SERIES_TYPE);
        let new_type = new_chosen.one(sonarr::SERIES_TYPE);
        let new_type = sonarr::requested_series_type(new_type.as_deref(), new.anime);
        let series_change = sonarr::SeriesChange {
            amendment: api.amendment(&old_chosen, &new_chosen).await?,
            series_type: if sonarr::requested_series_type(old_type.as_deref(), old.anime)
                == new_type
            {
                None
            } else {
                Some(sonarr::series_type(
                    new_type,
                    api.connection.flag("anime", false),
                    api.connection.text("series_type").as_deref(),
                )?)
            },
            monitor_future: (old.monitor_future != new.monitor_future)
                .then_some(new.monitor_future)
                .flatten(),
        };
        let id = series
            .get("id")
            .and_then(Value::as_i64)
            .unwrap_or(reference.id);
        let episodes = api.episodes(id).await?;
        let revision = sonarr::revise(&series, &episodes, &before, &after, &series_change);
        let saved = match revision.put {
            Some((put, moved)) => {
                let saved = api
                    .send("PUT", &format!("series/{id}?moveFiles={moved}"), Some(&put))
                    .await?;
                if saved.is_object() { saved } else { put }
            }
            None => series.clone(),
        };
        api.set_monitored(revision.unmonitor, false).await?;
        api.set_monitored(revision.monitor, true).await?;
        let search = new
            .search_now
            .unwrap_or_else(|| api.connection.flag("search_on_add", true));
        if search && let Some(added) = &revision.added {
            // The statistics of the series as it was read: monitoring
            // doesn't change which seasons have their files.
            for command in sonarr::searches(id, &series, &episodes, added) {
                api.command(command).await?;
            }
        }
        let status = api.status(&saved, &after, None, &mut None).await?;
        remember(&connection, &submission.request_id, &status.upstream_ref).await;
        Ok(into_status(status))
    }

    async fn status(
        connection: String,
        queries: Vec<acquisition::StatusQuery>,
    ) -> Result<Vec<acquisition::AcquisitionStatus>, PluginError> {
        let api = Api::open(&connection).await?;
        // One queue read serves every series when there are several.
        let queue = if queries.len() > 1 {
            Some(api.get("queue/details?includeEpisode=true").await?)
        } else {
            None
        };
        let mut redownloads = None;
        let mut out = Vec::with_capacity(queries.len());
        for query in queries {
            let Some(reference) = Ref::parse(&query.upstream_ref) else {
                out.push(into_status(sonarr::missing(&query.upstream_ref)));
                continue;
            };
            let want = want_of_query(&query, &reference);
            let status = match api.series(&reference).await? {
                Some(series) => {
                    api.status(&series, &want, queue.as_ref(), &mut redownloads)
                        .await?
                }
                None => sonarr::missing(&query.upstream_ref),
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
        let reference = reference(&query)?;
        let Some(series) = api.series(&reference).await? else {
            return Ok(());
        };
        let want = want_of_query(&query, &reference);
        let id = series
            .get("id")
            .and_then(Value::as_i64)
            .unwrap_or(reference.id);
        let episodes = if want.whole() {
            Vec::new()
        } else {
            api.episodes(id).await?
        };
        let cancellation = sonarr::cancel(&series, &episodes, &want);
        if let Some(put) = cancellation.put {
            api.send("PUT", &format!("series/{id}"), Some(&put)).await?;
        }
        api.set_monitored(cancellation.unmonitor, false).await?;
        Ok(())
    }

    async fn retry(
        connection: String,
        query: acquisition::StatusQuery,
    ) -> Result<acquisition::AcquisitionStatus, PluginError> {
        let api = Api::open(&connection).await?;
        let reference = reference(&query)?;
        let Some(series) = api.series(&reference).await? else {
            return Ok(into_status(sonarr::missing(&query.upstream_ref)));
        };
        let want = want_of_query(&query, &reference);
        let id = series
            .get("id")
            .and_then(Value::as_i64)
            .unwrap_or(reference.id);
        let episodes = if want.episodes.is_empty() {
            Vec::new()
        } else {
            api.episodes(id).await?
        };
        for command in sonarr::searches(id, &series, &episodes, &want) {
            api.command(command).await?;
        }
        Ok(into_status(
            api.status(&series, &want, None, &mut None).await?,
        ))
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
            "Sonarr has no requests of its own to approve or decline.".into(),
        ))
    }
}

impl background::Guest for Sonarr {
    async fn run_task(
        task: String,
        _cursor: Option<String>,
        _payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        Err(background::PluginError::BadInput(format!(
            "sonarr: unknown task `{task}`"
        )))
    }
}

export!(Sonarr);
