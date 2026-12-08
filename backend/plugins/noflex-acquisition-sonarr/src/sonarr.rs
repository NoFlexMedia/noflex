// SPDX-License-Identifier: AGPL-3.0-only
//
// Sonarr's decisions, as pure functions of its JSON: what to add, which
// seasons and episodes to (un)monitor on a series it already has, what to
// search, and what state a request is in. A request names a whole series,
// some seasons, some episodes or a mix; only what it names is ever
// touched. Writes start from the raw resource Sonarr returned, so fields
// this plugin doesn't model survive a PUT.

use serde_json::{Value, json};

use crate::common::{
    self, Download, Error, IdKind, OptionChoice, OptionField, OptionKind, Placement, Ref, State,
    Status, array, downloads_state,
};

/// The values Sonarr takes for `seriesType`, with their labels.
pub const SERIES_TYPES: [&str; 3] = ["standard", "daily", "anime"];
const SERIES_TYPE_LABELS: [&str; 3] = ["Standard", "Daily", "Anime"];

/// The key of the series type option.
pub const SERIES_TYPE: &str = "series-type";

/// What a request asks for: seasons and episodes, or with neither the
/// whole series.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Want {
    pub seasons: Vec<u32>,
    pub episodes: Vec<(u32, u32)>,
}

impl Want {
    pub fn whole(&self) -> bool {
        self.seasons.is_empty() && self.episodes.is_empty()
    }

    /// Whether the request covers this season as a whole.
    fn season(&self, season: u32) -> bool {
        if self.whole() {
            // A whole series means its numbered seasons; specials are asked
            // for by name.
            season > 0
        } else {
            self.seasons.contains(&season)
        }
    }

    /// Whether the request covers this episode, through its season or by
    /// name.
    fn episode(&self, season: u32, episode: u32) -> bool {
        self.season(season) || self.episodes.contains(&(season, episode))
    }

    /// The episodes as a ref attribute: `1x2,1x3`.
    pub fn encode_episodes(&self) -> Option<String> {
        (!self.episodes.is_empty()).then(|| {
            self.episodes
                .iter()
                .map(|(s, e)| format!("{s}x{e}"))
                .collect::<Vec<_>>()
                .join(",")
        })
    }

    pub fn decode_episodes(raw: &str) -> Vec<(u32, u32)> {
        raw.split(',')
            .filter_map(|p| {
                let (s, e) = p.trim().split_once('x')?;
                Some((s.parse().ok()?, e.parse().ok()?))
            })
            .collect()
    }

    /// What a status query asks about: its seasons, and the episodes its
    /// ref recorded at submit (a query carries no episodes of its own).
    pub fn of_query(seasons: &[u32], reference: &Ref) -> Self {
        Self {
            seasons: seasons.to_vec(),
            episodes: reference
                .attr("episodes")
                .map(Self::decode_episodes)
                .unwrap_or_default(),
        }
    }
}

/// How to find the series' TheTVDB id, which Sonarr keys series by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeriesId {
    Tvdb(i64),
    /// Look it up by another id: the search term, and the field and value
    /// a result must carry to be the same show.
    Lookup {
        term: String,
        field: &'static str,
        value: Value,
    },
}

pub fn series_id(ids: &[(IdKind, String)]) -> Result<SeriesId, Error> {
    if let Some(id) = common::find_id(ids, IdKind::Tvdb, &["series"]) {
        return Ok(SeriesId::Tvdb(id));
    }
    if let Some(imdb) = common::imdb_id(ids) {
        return Ok(SeriesId::Lookup {
            term: format!("imdb:{imdb}"),
            field: "imdbId",
            value: json!(imdb),
        });
    }
    if let Some(tmdb) = common::find_id(ids, IdKind::Tmdb, &["tv"]) {
        return Ok(SeriesId::Lookup {
            term: format!("tmdb:{tmdb}"),
            field: "tmdbId",
            value: json!(tmdb),
        });
    }
    Err(Error::BadInput(
        "Sonarr needs the series' TheTVDB id (or its IMDb or TMDb id to find it by), \
         and this title has none."
            .into(),
    ))
}

/// The TheTVDB id of the show a `series/lookup` answer names, matched on
/// the id it was looked up by: a fuzzy hit for another show is no answer.
pub fn looked_up_tvdb(results: &Value, field: &str, value: &Value) -> Option<i64> {
    array(results)
        .filter(|r| r.get(field) == Some(value))
        .find_map(|r| r.get("tvdbId")?.as_i64().filter(|id| *id > 0))
}

/// The series in a `GET series?tvdbId=` answer, matched on the id too
/// since older Sonarr ignores the filter and lists every series.
pub fn existing(list: &Value, tvdb_id: i64) -> Option<Value> {
    match list {
        Value::Array(items) => items
            .iter()
            .find(|s| s.get("tvdbId").and_then(Value::as_i64) == Some(tvdb_id))
            .cloned(),
        Value::Object(_) if list.get("tvdbId").and_then(Value::as_i64) == Some(tvdb_id) => {
            Some(list.clone())
        }
        _ => None,
    }
}

/// The show in a `series/lookup?term=tvdb:<id>` answer.
pub fn lookup_item(results: &Value, tvdb_id: i64) -> Option<Value> {
    existing(results, tvdb_id)
}

/// The major version of a `system/status` version string.
pub fn major_version(version: Option<&str>) -> u32 {
    version
        .and_then(|v| v.split('.').next())
        .and_then(|m| m.parse().ok())
        .unwrap_or(4)
}

/// Sonarr 3 refuses a series without a language profile; 4 has none. The
/// first is the one Sonarr 3 itself preselects.
pub fn language_profile(profiles: &Value) -> Option<i64> {
    array(profiles).find_map(|p| p.get("id")?.as_i64())
}

/// The series type a request asks for: its own choice, else `anime` for a
/// title discovery classes as anime.
pub fn requested_series_type(chosen: Option<&str>, anime: bool) -> Option<&str> {
    chosen.or(anime.then_some("anime"))
}

/// The series type a request adds with: what it asks for, else an anime
/// connection's `anime`, else the connection's.
pub fn series_type(
    option: Option<&str>,
    anime: bool,
    default: Option<&str>,
) -> Result<String, Error> {
    let wanted = option
        .or(anime.then_some("anime"))
        .or(default)
        .unwrap_or("standard");
    SERIES_TYPES
        .iter()
        .find(|t| t.eq_ignore_ascii_case(wanted))
        .map(|t| t.to_string())
        .ok_or_else(|| {
            Error::BadInput(format!(
                "`{wanted}` isn't a series type; use standard, daily or anime."
            ))
        })
}

/// How a new series is added.
#[derive(Debug, Clone, PartialEq)]
pub struct AddPlan {
    pub placement: Placement,
    pub series_type: String,
    pub season_folder: bool,
    /// Sonarr 3's language profile; `None` on 4.
    pub language_profile: Option<i64>,
    /// Whether seasons that appear later are monitored.
    pub monitor_new: bool,
    pub search: bool,
}

fn season_number(season: &Value) -> Option<u32> {
    season
        .get("seasonNumber")?
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// What to POST to add a series, built on Sonarr's own lookup of it. A
/// whole series is monitored with Sonarr's `all` (specials aside); named seasons are the
/// only ones monitored, sent without `addOptions.monitor` so Sonarr keeps
/// each season's flag as sent; episodes alone add every season unmonitored
/// and are monitored one by one once Sonarr has loaded them.
pub fn new_series(lookup: &Value, plan: &AddPlan, want: &Want) -> Result<Value, Error> {
    let mut body = lookup.clone();
    let Some(fields) = body.as_object_mut() else {
        return Err(Error::NotFound);
    };
    fields.insert("qualityProfileId".into(), json!(plan.placement.profile_id));
    fields.insert("rootFolderPath".into(), json!(plan.placement.root_folder));
    fields.insert("tags".into(), json!(plan.placement.tags));
    fields.insert("seriesType".into(), json!(plan.series_type));
    fields.insert("seasonFolder".into(), json!(plan.season_folder));
    fields.insert("monitored".into(), json!(true));
    fields.insert(
        "monitorNewItems".into(),
        json!(if plan.monitor_new { "all" } else { "none" }),
    );
    if let Some(language) = plan.language_profile {
        fields.insert("languageProfileId".into(), json!(language));
    }
    if want.whole() {
        // Sonarr 4 monitors by `addOptions.monitor`; early Sonarr 3 only by
        // the seasons' flags, so set both alike.
        if let Some(seasons) = fields.get_mut("seasons").and_then(Value::as_array_mut) {
            for season in seasons.iter_mut() {
                let monitored = season_number(season).is_some_and(|n| want.season(n));
                season["monitored"] = json!(monitored);
            }
        }
        fields.insert(
            "addOptions".into(),
            json!({
                "monitor": "all",
                "searchForMissingEpisodes": plan.search,
                "searchForCutoffUnmetEpisodes": false,
            }),
        );
        return Ok(body);
    }
    let seasons = fields
        .get_mut("seasons")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| Error::Internal("Sonarr's lookup of the series has no seasons".into()))?;
    let known: Vec<u32> = seasons.iter().filter_map(season_number).collect();
    if !want.seasons.is_empty() && !want.seasons.iter().any(|s| known.contains(s)) {
        return Err(Error::BadInput(format!(
            "Sonarr knows no season {} of this series.",
            join(&want.seasons)
        )));
    }
    for season in seasons.iter_mut() {
        let monitored = season_number(season).is_some_and(|n| want.seasons.contains(&n));
        season["monitored"] = json!(monitored);
    }
    fields.insert(
        "addOptions".into(),
        json!({
            "searchForMissingEpisodes": plan.search && !want.seasons.is_empty(),
            "searchForCutoffUnmetEpisodes": false,
        }),
    );
    Ok(body)
}

fn join(numbers: &[u32]) -> String {
    numbers
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// What adopting a series Sonarr already has changes on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Adoption {
    /// The series to PUT back, when it changes.
    pub put: Option<Value>,
    /// Requested seasons Sonarr doesn't know.
    pub unknown_seasons: Vec<u32>,
}

/// Monitor the series and the requested seasons on a series Sonarr has,
/// leaving every other season, the profile and the folder alone. Future
/// seasons start being monitored if the request asks, never stop.
pub fn adopt(series: &Value, want: &Want, monitor_future: bool) -> Adoption {
    let mut put = series.clone();
    let mut changed = false;
    if !flag(&put, "monitored") {
        put["monitored"] = json!(true);
        changed = true;
    }
    let mut known = Vec::new();
    if let Some(seasons) = put.get_mut("seasons").and_then(Value::as_array_mut) {
        for season in seasons.iter_mut() {
            let Some(number) = season_number(season) else {
                continue;
            };
            known.push(number);
            if want.season(number) && !flag(season, "monitored") {
                season["monitored"] = json!(true);
                changed = true;
            }
        }
    }
    // Only Sonarr 4 has `monitorNewItems`; adding it to a 3 series would
    // do nothing.
    if monitor_future
        && put
            .get("monitorNewItems")
            .is_some_and(|v| v.as_str() != Some("all"))
    {
        put["monitorNewItems"] = json!("all");
        changed = true;
    }
    Adoption {
        put: changed.then_some(put),
        unknown_seasons: want
            .seasons
            .iter()
            .copied()
            .filter(|s| !known.contains(s))
            .collect(),
    }
}

/// One episode of `GET episode?seriesId=`.
#[derive(Debug, Clone, PartialEq)]
pub struct Episode {
    pub id: i64,
    pub season: u32,
    pub episode: u32,
    pub monitored: bool,
    pub has_file: bool,
    /// Unix seconds; `None` when Sonarr has no air date yet.
    pub airs_at: Option<i64>,
}

pub fn episodes(list: &Value) -> Vec<Episode> {
    array(list)
        .filter_map(|e| {
            Some(Episode {
                id: e.get("id")?.as_i64()?,
                season: u32::try_from(e.get("seasonNumber")?.as_u64()?).ok()?,
                episode: u32::try_from(e.get("episodeNumber")?.as_u64()?).ok()?,
                monitored: flag(e, "monitored"),
                has_file: flag(e, "hasFile"),
                airs_at: e
                    .get("airDateUtc")
                    .and_then(Value::as_str)
                    .and_then(common::unix_secs),
            })
        })
        .collect()
}

/// The ids of the requested episodes, and of every episode of the
/// requested seasons, that aren't monitored yet.
pub fn to_monitor(episodes: &[Episode], want: &Want) -> Vec<i64> {
    episodes
        .iter()
        .filter(|e| !e.monitored && want.episode(e.season, e.episode))
        .map(|e| e.id)
        .collect()
}

/// Requested episodes Sonarr hasn't loaded (a series just added is
/// refreshed in the background).
pub fn unloaded(episodes: &[Episode], want: &Want) -> Vec<(u32, u32)> {
    want.episodes
        .iter()
        .copied()
        .filter(|(s, n)| !episodes.iter().any(|e| e.season == *s && e.episode == *n))
        .collect()
}

/// Every aired, monitored episode of the season is on disk (Sonarr's
/// `episodeCount` counts exactly those, so an airing season isn't held
/// back by episodes still to come). A season with none aired isn't
/// complete.
pub fn season_complete(season: &Value) -> bool {
    let stats = season.get("statistics");
    let count = |key: &str| {
        stats
            .and_then(|s| s.get(key))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let aired = count("episodeCount");
    aired > 0 && count("episodeFileCount") >= aired
}

fn seasons(series: &Value) -> impl Iterator<Item = &Value> {
    array(series.get("seasons").unwrap_or(&Value::Null))
}

pub fn complete_seasons(series: &Value) -> Vec<u32> {
    seasons(series)
        .filter(|s| season_complete(s))
        .filter_map(season_number)
        .collect()
}

pub fn monitored_seasons(series: &Value) -> Vec<u32> {
    seasons(series)
        .filter(|s| flag(s, "monitored"))
        .filter_map(season_number)
        .collect()
}

/// The searches that fetch what a request asks for and Sonarr lacks: the
/// whole series in one search, each incomplete requested season, and the
/// requested episodes without a file.
pub fn searches(series_id: i64, series: &Value, episodes: &[Episode], want: &Want) -> Vec<Value> {
    let incomplete: Vec<u32> = seasons(series)
        .filter(|s| !season_complete(s))
        .filter_map(season_number)
        .filter(|n| want.season(*n))
        .collect();
    let mut commands = Vec::new();
    if want.whole() {
        if !incomplete.is_empty() {
            commands.push(json!({ "name": "SeriesSearch", "seriesId": series_id }));
        }
        return commands;
    }
    for season in incomplete {
        commands.push(json!({
            "name": "SeasonSearch",
            "seriesId": series_id,
            "seasonNumber": season,
        }));
    }
    let missing: Vec<i64> = episodes
        .iter()
        .filter(|e| !e.has_file && want.episodes.contains(&(e.season, e.episode)))
        .filter(|e| !want.seasons.contains(&e.season))
        .map(|e| e.id)
        .collect();
    if !missing.is_empty() {
        commands.push(json!({ "name": "EpisodeSearch", "episodeIds": missing }));
    }
    commands
}

/// What cancelling changes: a whole series stops being monitored (its
/// seasons keep their flags, so monitoring it again restores them); named
/// seasons and episodes stop being monitored and nothing else does.
#[derive(Debug, Clone, PartialEq)]
pub struct Cancellation {
    pub put: Option<Value>,
    pub unmonitor: Vec<i64>,
}

pub fn cancel(series: &Value, episodes: &[Episode], want: &Want) -> Cancellation {
    if want.whole() {
        let put = flag(series, "monitored").then(|| {
            let mut put = series.clone();
            put["monitored"] = json!(false);
            put
        });
        return Cancellation {
            put,
            unmonitor: Vec::new(),
        };
    }
    let mut put = series.clone();
    let mut changed = false;
    if let Some(list) = put.get_mut("seasons").and_then(Value::as_array_mut) {
        for season in list.iter_mut() {
            if season_number(season).is_some_and(|n| want.seasons.contains(&n))
                && flag(season, "monitored")
            {
                season["monitored"] = json!(false);
                changed = true;
            }
        }
    }
    Cancellation {
        put: changed.then_some(put),
        unmonitor: episodes
            .iter()
            .filter(|e| e.monitored && want.episode(e.season, e.episode))
            .map(|e| e.id)
            .collect(),
    }
}

/// What updating a request changes on a series Sonarr has.
#[derive(Debug, Clone, PartialEq)]
pub struct Revision {
    /// The series to PUT back, when it changes, and whether its folder
    /// moves.
    pub put: Option<(Value, bool)>,
    /// Episodes to monitor: everything the request now names that isn't.
    pub monitor: Vec<i64>,
    /// Episodes to unmonitor: those only the old request named.
    pub unmonitor: Vec<i64>,
    /// What the request names that it didn't before, to search for;
    /// `None` when nothing.
    pub added: Option<Want>,
}

/// What a series' settings change to, beside its seasons.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeriesChange {
    pub amendment: common::Amendment,
    pub series_type: Option<String>,
    /// Whether seasons still to come are monitored, when that changed.
    pub monitor_future: Option<bool>,
}

/// Move a series Sonarr has from what a request asked for (`before`) to
/// what it asks for now (`after`): seasons and episodes it now names are
/// monitored, those only `before` named are unmonitored, and everything
/// else, including seasons someone else monitors, stays as it is.
pub fn revise(
    series: &Value,
    episodes: &[Episode],
    before: &Want,
    after: &Want,
    change: &SeriesChange,
) -> Revision {
    let (mut put, mut moved, mut changed) = match common::amend(series, &change.amendment) {
        Some((put, moved)) => (put, moved, true),
        None => (series.clone(), false, false),
    };
    if !flag(&put, "monitored") {
        put["monitored"] = json!(true);
        changed = true;
    }
    if let Some(kind) = &change.series_type
        && put.get("seriesType").and_then(Value::as_str) != Some(kind.as_str())
    {
        put["seriesType"] = json!(kind);
        changed = true;
    }
    // Only Sonarr 4 has `monitorNewItems`.
    if let Some(future) = change.monitor_future
        && let Some(current) = put.get("monitorNewItems")
    {
        let wanted = if future { "all" } else { "none" };
        if current.as_str() != Some(wanted) {
            put["monitorNewItems"] = json!(wanted);
            changed = true;
        }
    }
    let mut known = Vec::new();
    if let Some(list) = put.get_mut("seasons").and_then(Value::as_array_mut) {
        for season in list.iter_mut() {
            let Some(number) = season_number(season) else {
                continue;
            };
            known.push(number);
            let monitored = flag(season, "monitored");
            if after.season(number) && !monitored {
                season["monitored"] = json!(true);
                changed = true;
            } else if before.season(number) && !after.season(number) && monitored {
                season["monitored"] = json!(false);
                changed = true;
            }
        }
    }
    if !changed {
        moved = false;
    }
    let added = if after.whole() {
        // An empty `Want` is the whole series.
        (!before.whole()).then(Want::default)
    } else {
        let added = Want {
            seasons: after
                .seasons
                .iter()
                .copied()
                .filter(|s| !before.season(*s))
                .collect(),
            episodes: after
                .episodes
                .iter()
                .copied()
                .filter(|(s, e)| !before.episode(*s, *e))
                .collect(),
        };
        (!added.whole()).then_some(added)
    };
    Revision {
        put: changed.then_some((put, moved)),
        monitor: to_monitor(episodes, after),
        unmonitor: episodes
            .iter()
            .filter(|e| {
                e.monitored
                    && before.episode(e.season, e.episode)
                    && !after.episode(e.season, e.episode)
            })
            .map(|e| e.id)
            .collect(),
        added,
    }
}

/// The fields of a series resource the plugin decides on.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub id: i64,
    pub tvdb_id: i64,
    pub title_slug: Option<String>,
    pub monitored: bool,
}

impl Series {
    pub fn read(value: &Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_i64().filter(|id| *id > 0)?,
            tvdb_id: value.get("tvdbId").and_then(Value::as_i64).unwrap_or(0),
            title_slug: value
                .get("titleSlug")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            monitored: flag(value, "monitored"),
        })
    }

    pub fn reference(&self, want: &Want) -> Ref {
        let reference = Ref::new("series", self.id).with("tvdb", self.tvdb_id);
        match want.encode_episodes() {
            Some(episodes) => reference.with("episodes", episodes),
            None => reference,
        }
    }

    pub fn url(&self, site: &str) -> String {
        match &self.title_slug {
            Some(slug) => format!("{site}/series/{slug}"),
            None => format!("{site}/series/tvdb-{}", self.tvdb_id),
        }
    }
}

/// Queue items of one series that fall within a request.
pub fn queue_for(queue: &Value, series_id: i64, want: &Want) -> Value {
    Value::Array(
        array(queue)
            .filter(|i| {
                i.get("seriesId")
                    .and_then(Value::as_i64)
                    .is_none_or(|s| s == series_id)
            })
            .filter(|i| {
                if want.whole() {
                    return true;
                }
                let season = i
                    .get("seasonNumber")
                    .or_else(|| i.get("episode").and_then(|e| e.get("seasonNumber")))
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok());
                let episode = i
                    .get("episode")
                    .and_then(|e| e.get("episodeNumber"))
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok());
                match (season, episode) {
                    (Some(s), Some(e)) => want.episode(s, e),
                    (Some(s), None) => {
                        want.season(s) || want.episodes.iter().any(|(ws, _)| *ws == s)
                    }
                    _ => false,
                }
            })
            .cloned()
            .collect(),
    )
}

/// Whether the state of these downloads depends on Sonarr's
/// `autoRedownloadFailed`: only when all of them failed.
pub fn needs_redownload_setting(downloads: &[Download]) -> bool {
    !downloads.is_empty() && downloads.iter().all(|d| d.failed)
}

/// How much of a request Sonarr has on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Coverage {
    All,
    Some,
    None,
    /// None, and nothing asked for has aired yet.
    NoneAired,
}

fn coverage(series: &Value, episodes: Option<&[Episode]>, want: &Want, now: i64) -> Coverage {
    let mut complete = 0;
    let mut wanted = 0;
    let mut any_files = false;
    let mut any_aired = false;
    for season in seasons(series) {
        let Some(number) = season_number(season) else {
            continue;
        };
        if !want.season(number) {
            continue;
        }
        let stats = season.get("statistics");
        let count = |key: &str| {
            stats
                .and_then(|s| s.get(key))
                .and_then(Value::as_i64)
                .unwrap_or(0)
        };
        if want.whole() && count("totalEpisodeCount") == 0 {
            // A season announced with no episodes isn't part of "all".
            continue;
        }
        wanted += 1;
        any_files |= count("episodeFileCount") > 0;
        any_aired |= count("episodeCount") > 0;
        if season_complete(season) {
            complete += 1;
        }
    }
    // Requested seasons Sonarr doesn't list count as wanted and missing.
    wanted += want
        .seasons
        .iter()
        .filter(|s| !seasons(series).any(|season| season_number(season) == Some(**s)))
        .count();
    for (s, e) in &want.episodes {
        if want.seasons.contains(s) {
            continue;
        }
        wanted += 1;
        let found = episodes
            .unwrap_or_default()
            .iter()
            .find(|ep| ep.season == *s && ep.episode == *e);
        match found {
            Some(ep) if ep.has_file => {
                complete += 1;
                any_files = true;
            }
            Some(ep) => any_aired |= ep.airs_at.is_some_and(|t| t <= now),
            None => {}
        }
    }
    if wanted > 0 && complete == wanted {
        Coverage::All
    } else if any_files {
        Coverage::Some
    } else if !any_aired {
        Coverage::NoneAired
    } else {
        Coverage::None
    }
}

/// A request's state from its series, the series' episodes (needed only
/// for requests naming episodes) and its queue. `now` is Unix seconds.
pub fn status(
    site: &str,
    series: &Value,
    episodes: Option<&[Episode]>,
    want: &Want,
    downloads: Vec<Download>,
    redownloads_failed: bool,
    now: i64,
) -> Result<Status, Error> {
    let parsed = Series::read(series)
        .ok_or_else(|| Error::Internal("Sonarr answered a series without an id".into()))?;
    let mut progress = None;
    let mut message = None;
    let from_downloads = downloads_state(&downloads, redownloads_failed);
    let state = match coverage(series, episodes, want, now) {
        Coverage::All => State::Available,
        Coverage::Some => {
            if let Some((_, p, m)) = &from_downloads {
                progress = *p;
                message.clone_from(m);
            }
            State::PartiallyAvailable
        }
        cover => match from_downloads {
            Some((state, p, m)) => {
                progress = p;
                message = m;
                state
            }
            None if !parsed.monitored => {
                message = Some("Sonarr isn't monitoring this series.".into());
                State::Submitted
            }
            None if cover == Coverage::NoneAired => State::AwaitingRelease,
            None => State::Searching,
        },
    };
    let unknown: Vec<u32> = want
        .seasons
        .iter()
        .copied()
        .filter(|s| !seasons(series).any(|season| season_number(season) == Some(*s)))
        .collect();
    if message.is_none() && !unknown.is_empty() {
        message = Some(format!("Sonarr knows no season {}.", join(&unknown)));
    }
    Ok(Status {
        upstream_ref: parsed.reference(want).to_string(),
        state,
        progress,
        downloads,
        message,
        complete_seasons: complete_seasons(series),
        upstream_url: Some(parsed.url(site)),
    })
}

/// The state of a series Sonarr no longer has.
pub fn missing(reference: &str) -> Status {
    Status {
        upstream_ref: reference.to_string(),
        state: State::Missing,
        progress: None,
        downloads: Vec::new(),
        message: Some("Sonarr no longer has this series.".into()),
        complete_seasons: Vec::new(),
        upstream_url: None,
    }
}

/// What `describe` reports of a Sonarr connection.
#[derive(Debug, Clone, PartialEq)]
pub struct Described {
    pub version: Option<String>,
    pub options: Vec<OptionField>,
    pub warnings: Vec<String>,
}

/// The connection's defaults, as an administrator set them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Defaults {
    pub profile: Option<String>,
    pub root_folder: Option<String>,
    pub tags: Vec<String>,
    pub series_type: Option<String>,
    /// The connection is for anime.
    pub anime: bool,
}

/// `describe` from `system/status`, `qualityprofile`, `rootfolder`, `tag`
/// and, on Sonarr 3, `languageprofile`.
pub fn describe(
    system: &Value,
    profiles: &Value,
    folders: &Value,
    tags: &Value,
    language_profiles: Option<&Value>,
    defaults: &Defaults,
) -> Result<Described, Error> {
    let version = common::check_app(system, "Sonarr")?;
    let profiles = common::profile_choices(profiles);
    let root_folders = common::root_choices(folders);
    let tags = common::tag_choices(tags);
    let mut warnings = common::default_warnings(
        "Sonarr",
        &profiles,
        &root_folders,
        &tags,
        defaults.profile.as_deref(),
        defaults.root_folder.as_deref(),
        &defaults.tags,
    );
    if let Some(languages) = language_profiles
        && language_profile(languages).is_none()
    {
        warnings.push("Sonarr 3 has no language profile, so it can't add series.".into());
    }
    if let Err(Error::BadInput(message)) = series_type(None, false, defaults.series_type.as_deref())
    {
        warnings.push(message);
    }
    let mut options = common::placement_options(
        "Sonarr",
        &profiles,
        &root_folders,
        &tags,
        defaults.profile.as_deref(),
        defaults.root_folder.as_deref(),
        &defaults.tags,
    );
    let default_type = series_type(None, defaults.anime, defaults.series_type.as_deref()).ok();
    options.push(OptionField {
        key: SERIES_TYPE,
        label: "Series type",
        description: Some("How Sonarr numbers the series' episodes."),
        kind: OptionKind::Choice,
        choices: SERIES_TYPES
            .iter()
            .zip(SERIES_TYPE_LABELS)
            .map(|(value, label)| OptionChoice {
                value: value.to_string(),
                label: label.into(),
                detail: None,
                is_default: default_type.as_deref() == Some(*value),
            })
            .collect(),
    });
    Ok(Described {
        version,
        options,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::common::downloads;

    const SERIES: &str = include_str!("../fixtures/series.json");
    const SERIES_V3: &str = include_str!("../fixtures/series_v3.json");
    const LOOKUP: &str = include_str!("../fixtures/lookup.json");
    const EPISODES: &str = include_str!("../fixtures/episodes.json");
    const QUEUE: &str = include_str!("../fixtures/queue_details.json");
    const SYSTEM_V3: &str = include_str!("../fixtures/system_status_v3.json");
    const SYSTEM_V4: &str = include_str!("../fixtures/system_status_v4.json");
    const PROFILES: &str = include_str!("../fixtures/qualityprofile.json");
    const FOLDERS: &str = include_str!("../fixtures/rootfolder.json");
    const TAGS: &str = include_str!("../fixtures/tag.json");
    const LANGUAGES: &str = include_str!("../fixtures/languageprofile_v3.json");

    /// Well after every episode in the fixtures aired but before S3's.
    const NOW: i64 = 1_700_000_000;

    fn parse(text: &str) -> Value {
        serde_json::from_str(text).expect("fixture parses")
    }

    fn lookup() -> Value {
        parse(LOOKUP)[0].clone()
    }

    fn want(seasons: &[u32], episodes: &[(u32, u32)]) -> Want {
        Want {
            seasons: seasons.to_vec(),
            episodes: episodes.to_vec(),
        }
    }

    fn plan(search: bool, language_profile: Option<i64>) -> AddPlan {
        AddPlan {
            placement: Placement {
                profile_id: 6,
                root_folder: "/tv".into(),
                tags: vec![2],
            },
            series_type: "standard".into(),
            season_folder: true,
            language_profile,
            monitor_new: false,
            search,
        }
    }

    fn season_flags(series: &Value) -> Vec<(u32, bool)> {
        seasons(series)
            .map(|s| (season_number(s).expect("number"), flag(s, "monitored")))
            .collect()
    }

    #[test]
    fn series_ids_prefer_tvdb_then_look_up() {
        let ids = vec![
            (IdKind::Tmdb, "tv/1399".to_string()),
            (IdKind::Tvdb, "series/121361".to_string()),
        ];
        assert_eq!(series_id(&ids), Ok(SeriesId::Tvdb(121361)));
        assert_eq!(
            series_id(&ids[..1]),
            Ok(SeriesId::Lookup {
                term: "tmdb:1399".into(),
                field: "tmdbId",
                value: json!(1399),
            })
        );
        let imdb = vec![(IdKind::Imdb, "tt0944947".to_string())];
        assert!(
            matches!(series_id(&imdb), Ok(SeriesId::Lookup { term, .. }) if term == "imdb:tt0944947")
        );
        assert!(matches!(series_id(&[]), Err(Error::BadInput(m)) if m.contains("TheTVDB")));
        let results = json!([
            {"title": "Other", "tvdbId": 5, "tmdbId": 77},
            {"title": "Game of Thrones", "tvdbId": 121361, "tmdbId": 1399}
        ]);
        assert_eq!(
            looked_up_tvdb(&results, "tmdbId", &json!(1399)),
            Some(121361)
        );
        assert_eq!(looked_up_tvdb(&results, "tmdbId", &json!(1)), None);
    }

    #[test]
    fn versions_and_language_profiles() {
        assert_eq!(major_version(Some("3.0.10.1567")), 3);
        assert_eq!(major_version(Some("4.0.9.2244")), 4);
        assert_eq!(major_version(None), 4);
        assert_eq!(language_profile(&parse(LANGUAGES)), Some(1));
    }

    #[test]
    fn series_type_falls_back_to_anime_connections() {
        assert_eq!(series_type(None, false, None).as_deref(), Ok("standard"));
        assert_eq!(
            series_type(None, true, Some("standard")).as_deref(),
            Ok("anime")
        );
        assert_eq!(
            series_type(Some("daily"), true, None).as_deref(),
            Ok("daily")
        );
        assert!(series_type(Some("weekly"), false, None).is_err());
        // Discovery's anime class stands in for an unset series type, never
        // over one a request chose.
        assert_eq!(requested_series_type(None, true), Some("anime"));
        assert_eq!(requested_series_type(Some("daily"), true), Some("daily"));
        assert_eq!(requested_series_type(None, false), None);
    }

    #[test]
    fn new_whole_series_monitors_all() {
        let body = new_series(&lookup(), &plan(true, None), &Want::default()).expect("body");
        assert_eq!(
            body["addOptions"],
            json!({"monitor": "all", "searchForMissingEpisodes": true,
                   "searchForCutoffUnmetEpisodes": false})
        );
        assert_eq!(
            season_flags(&body),
            vec![(0, false), (1, true), (2, true), (3, true)]
        );
        assert_eq!(body["qualityProfileId"], 6);
        assert_eq!(body["monitorNewItems"], "none");
        assert!(body.get("languageProfileId").is_none());
        // Lookup fields Sonarr needs to add it pass through.
        assert_eq!(body["titleSlug"], "game-of-thrones");
        assert_eq!(body["images"][0]["coverType"], "banner");
    }

    #[test]
    fn new_series_with_seasons_monitors_only_those() {
        let body = new_series(&lookup(), &plan(true, Some(1)), &want(&[2], &[])).expect("body");
        assert_eq!(
            season_flags(&body),
            vec![(0, false), (1, false), (2, true), (3, false)]
        );
        assert!(body["addOptions"].get("monitor").is_none());
        assert_eq!(body["addOptions"]["searchForMissingEpisodes"], true);
        assert_eq!(body["languageProfileId"], 1);
        assert!(matches!(
            new_series(&lookup(), &plan(true, None), &want(&[9], &[])),
            Err(Error::BadInput(_))
        ));
    }

    #[test]
    fn new_series_for_episodes_monitors_no_season_and_searches_nothing() {
        let body = new_series(&lookup(), &plan(true, None), &want(&[], &[(1, 1)])).expect("body");
        assert!(season_flags(&body).iter().all(|(_, m)| !m));
        assert_eq!(body["monitored"], true);
        assert_eq!(body["addOptions"]["searchForMissingEpisodes"], false);
    }

    #[test]
    fn adopting_touches_only_the_requested_seasons() {
        let series = parse(SERIES);
        assert_eq!(
            season_flags(&series),
            vec![(0, false), (1, true), (2, true), (3, false)]
        );
        let adoption = adopt(&series, &want(&[3], &[]), false);
        let put = adoption.put.expect("changes");
        assert_eq!(
            season_flags(&put),
            vec![(0, false), (1, true), (2, true), (3, true)]
        );
        assert!(adoption.unknown_seasons.is_empty());
        // Unmodelled fields, the profile and the folder survive the write.
        assert_eq!(put["qualityProfileId"], series["qualityProfileId"]);
        assert_eq!(put["path"], series["path"]);
        assert_eq!(put["customField"], series["customField"]);
        assert_eq!(
            put["seasons"][3]["statistics"],
            series["seasons"][3]["statistics"]
        );
        assert_eq!(put["monitorNewItems"], "none");

        // Already monitored: nothing to write.
        assert_eq!(adopt(&series, &want(&[1], &[]), false).put, None);
        // Episodes alone leave seasons be.
        assert_eq!(adopt(&series, &want(&[], &[(3, 1)]), false).put, None);
        // A whole series monitors its numbered seasons, not specials.
        let whole = adopt(&series, &Want::default(), true).put.expect("changes");
        assert_eq!(
            season_flags(&whole),
            vec![(0, false), (1, true), (2, true), (3, true)]
        );
        assert_eq!(whole["monitorNewItems"], "all");
        let unknown = adopt(&series, &want(&[2, 7], &[]), false);
        assert_eq!(unknown.unknown_seasons, vec![7]);
    }

    #[test]
    fn adopting_turns_on_an_unmonitored_series() {
        let mut series = parse(SERIES);
        series["monitored"] = json!(false);
        let put = adopt(&series, &want(&[1], &[]), false)
            .put
            .expect("changes");
        assert_eq!(put["monitored"], true);
    }

    #[test]
    fn sonarr_3_series_get_no_monitor_new_items() {
        let series = parse(SERIES_V3);
        let put = adopt(&series, &Want::default(), true).put.expect("changes");
        assert!(put.get("monitorNewItems").is_none());
        assert_eq!(put["languageProfileId"], 1);
    }

    #[test]
    fn episodes_to_monitor_and_search() {
        let list = episodes(&parse(EPISODES));
        assert_eq!(list.len(), 6);
        assert_eq!(to_monitor(&list, &want(&[3], &[])), vec![301]);
        assert_eq!(to_monitor(&list, &want(&[], &[(0, 1), (1, 1)])), vec![1]);
        assert_eq!(unloaded(&list, &want(&[], &[(2, 2), (4, 1)])), vec![(4, 1)]);

        let series = parse(SERIES);
        assert_eq!(
            searches(7, &series, &list, &want(&[1, 2], &[])),
            vec![json!({"name": "SeasonSearch", "seriesId": 7, "seasonNumber": 2})]
        );
        assert_eq!(
            searches(7, &series, &list, &want(&[], &[(2, 1), (2, 2), (1, 1)])),
            vec![json!({"name": "EpisodeSearch", "episodeIds": [202]})]
        );
        assert_eq!(
            searches(7, &series, &list, &Want::default()),
            vec![json!({"name": "SeriesSearch", "seriesId": 7})]
        );
    }

    #[test]
    fn cancelling_unmonitors_only_what_was_asked() {
        let series = parse(SERIES);
        let list = episodes(&parse(EPISODES));
        let seasons_cancel = cancel(&series, &list, &want(&[1], &[]));
        let put = seasons_cancel.put.expect("changes");
        assert_eq!(
            season_flags(&put),
            vec![(0, false), (1, false), (2, true), (3, false)]
        );
        assert_eq!(put["monitored"], true);
        assert_eq!(seasons_cancel.unmonitor, vec![101, 102]);

        let episodes_cancel = cancel(&series, &list, &want(&[], &[(1, 2)]));
        assert_eq!(episodes_cancel.put, None);
        assert_eq!(episodes_cancel.unmonitor, vec![102]);

        let whole = cancel(&series, &list, &Want::default());
        let put = whole.put.expect("changes");
        assert_eq!(put["monitored"], false);
        assert_eq!(season_flags(&put), season_flags(&series));
        assert!(whole.unmonitor.is_empty());
    }

    #[test]
    fn an_update_moves_monitoring_from_the_old_seasons_to_the_new() {
        let series = parse(SERIES);
        let list = episodes(&parse(EPISODES));
        let change = SeriesChange {
            series_type: Some("anime".into()),
            monitor_future: Some(true),
            ..Default::default()
        };
        let revision = revise(
            &series,
            &list,
            &want(&[1, 2], &[]),
            &want(&[2, 3], &[]),
            &change,
        );
        let (put, moved) = revision.put.expect("changes");
        assert!(!moved);
        assert_eq!(
            season_flags(&put),
            vec![(0, false), (1, false), (2, true), (3, true)]
        );
        assert_eq!(put["seriesType"], "anime");
        assert_eq!(put["monitorNewItems"], "all");
        assert_eq!(revision.monitor, vec![301]);
        assert_eq!(revision.unmonitor, vec![101, 102]);
        assert_eq!(revision.added, Some(want(&[3], &[])));

        let narrowed = revise(
            &series,
            &list,
            &Want::default(),
            &want(&[1], &[]),
            &SeriesChange::default(),
        );
        let (put, _) = narrowed.put.expect("changes");
        assert_eq!(
            season_flags(&put),
            vec![(0, false), (1, true), (2, false), (3, false)],
            "a whole series narrowed to a season stops the others"
        );
        assert_eq!(narrowed.unmonitor, vec![201, 202]);
        assert_eq!(narrowed.added, None);

        let same = revise(
            &series,
            &list,
            &want(&[1, 2], &[]),
            &want(&[1, 2], &[]),
            &SeriesChange::default(),
        );
        assert_eq!(same.put, None);
        assert!(same.unmonitor.is_empty());
        assert_eq!(same.added, None);
    }

    #[test]
    fn complete_seasons_count_aired_monitored_episodes() {
        let series = parse(SERIES);
        assert_eq!(complete_seasons(&series), vec![1]);
        assert_eq!(monitored_seasons(&series), vec![1, 2]);
    }

    #[test]
    fn season_packs_count_once() {
        let queue = parse(QUEUE);
        let scoped = queue_for(&queue, 7, &want(&[2], &[]));
        let list = downloads(&scoped);
        assert_eq!(list.len(), 1, "{list:?}");
        assert_eq!(list[0].season, Some(2));
        assert_eq!(list[0].episode, None);
        assert_eq!(list[0].size_bytes, Some(20_000_000_000));
        let single = downloads(&queue_for(&queue, 7, &want(&[], &[(3, 1)])));
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].episode, Some(1));
        assert_eq!(downloads(&queue_for(&queue, 7, &Want::default())).len(), 2);
    }

    /// The state table: a request's scope against the fixture series.
    #[test]
    fn state_table() {
        let series = parse(SERIES);
        let list = episodes(&parse(EPISODES));
        let queue = parse(QUEUE);
        let cases: Vec<(Want, bool, State)> = vec![
            // Season 1 is complete.
            (want(&[1], &[]), false, State::Available),
            // Season 2 has one of two aired episodes and a pack downloading.
            (want(&[2], &[]), true, State::PartiallyAvailable),
            (want(&[1, 2], &[]), false, State::PartiallyAvailable),
            // Season 3 hasn't aired; its one queued episode leads.
            (want(&[3], &[]), true, State::Queued),
            (want(&[3], &[]), false, State::AwaitingRelease),
            (want(&[], &[(1, 1)]), false, State::Available),
            (want(&[], &[(2, 2)]), false, State::Searching),
            (want(&[], &[(2, 2)]), true, State::Downloading),
            (
                want(&[], &[(1, 1), (2, 2)]),
                false,
                State::PartiallyAvailable,
            ),
            (want(&[], &[(3, 1)]), false, State::AwaitingRelease),
            (Want::default(), false, State::PartiallyAvailable),
        ];
        for (index, (want, with_queue, expected)) in cases.into_iter().enumerate() {
            let items = if with_queue {
                downloads(&queue_for(&queue, 7, &want))
            } else {
                Vec::new()
            };
            let status =
                status("http://s", &series, Some(&list), &want, items, true, NOW).expect("status");
            assert_eq!(status.state, expected, "case {index}: {want:?}");
            assert_eq!(status.complete_seasons, vec![1]);
        }
    }

    #[test]
    fn unmonitored_series_without_files_is_submitted() {
        let mut series = parse(SERIES);
        series["monitored"] = json!(false);
        let partial = status(
            "http://s",
            &series,
            None,
            &want(&[2], &[]),
            Vec::new(),
            true,
            NOW,
        );
        // Season 2 has a file, so it's partly there whatever monitoring says.
        assert_eq!(partial.expect("status").state, State::PartiallyAvailable);
        let mut fresh = parse(LOOKUP)[0].clone();
        fresh["id"] = json!(9);
        fresh["monitored"] = json!(false);
        let submitted = status(
            "http://s",
            &fresh,
            None,
            &want(&[1], &[]),
            Vec::new(),
            true,
            NOW,
        )
        .expect("status");
        assert_eq!(submitted.state, State::Submitted);
    }

    #[test]
    fn status_refs_and_urls() {
        let series = parse(SERIES);
        let status = status(
            "http://nas:8989",
            &series,
            None,
            &want(&[2, 8], &[(3, 1)]),
            Vec::new(),
            true,
            NOW,
        )
        .expect("status");
        assert_eq!(status.upstream_ref, "series/7;tvdb=121361;episodes=3x1");
        assert_eq!(
            status.upstream_url.as_deref(),
            Some("http://nas:8989/series/game-of-thrones")
        );
        assert_eq!(status.message.as_deref(), Some("Sonarr knows no season 8."));
        let reference = Ref::parse(&status.upstream_ref).expect("ref");
        assert_eq!(Want::of_query(&[2], &reference), want(&[2], &[(3, 1)]));
    }

    #[test]
    fn describes_v3_and_v4() {
        let defaults = Defaults {
            profile: Some("HD-1080p".into()),
            root_folder: Some("/tv".into()),
            tags: vec![],
            series_type: Some("standard".into()),
            anime: true,
        };
        let v4 = describe(
            &parse(SYSTEM_V4),
            &parse(PROFILES),
            &parse(FOLDERS),
            &parse(TAGS),
            None,
            &defaults,
        )
        .expect("v4");
        assert_eq!(v4.version.as_deref(), Some("4.0.9.2244"));
        assert!(v4.warnings.is_empty(), "{:?}", v4.warnings);
        let keys: Vec<&str> = v4.options.iter().map(|o| o.key).collect();
        assert_eq!(keys, ["profile", "root-folder", "tags", SERIES_TYPE]);
        let types = &v4.options[3];
        // An anime connection adds anime unless a request says otherwise.
        assert_eq!(
            types
                .choices
                .iter()
                .filter(|c| c.is_default)
                .map(|c| c.value.as_str())
                .collect::<Vec<_>>(),
            ["anime"]
        );
        let v3 = describe(
            &parse(SYSTEM_V3),
            &parse(PROFILES),
            &parse(FOLDERS),
            &parse(TAGS),
            Some(&json!([])),
            &defaults,
        )
        .expect("v3");
        assert_eq!(major_version(v3.version.as_deref()), 3);
        assert_eq!(
            v3.warnings,
            vec!["Sonarr 3 has no language profile, so it can't add series."]
        );
        let radarr = json!({"appName": "Radarr", "version": "5.0"});
        assert!(describe(&radarr, &json!([]), &json!([]), &json!([]), None, &defaults).is_err());
    }
}
