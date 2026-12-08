// SPDX-License-Identifier: AGPL-3.0-only
//
// Radarr's decisions, as pure functions of its JSON: what to add, what to
// change on a film it already has, and what state a film is in. Writes
// start from the raw resource Radarr returned, so fields this plugin
// doesn't model survive a PUT.

use serde_json::{Value, json};

use crate::common::{
    self, Download, Error, IdKind, OptionChoice, OptionField, OptionKind, Placement, Ref, State,
    Status, downloads_state,
};

/// The values Radarr takes for `minimumAvailability`, with their labels.
pub const AVAILABILITIES: [&str; 3] = ["announced", "inCinemas", "released"];
const AVAILABILITY_LABELS: [&str; 3] = ["Announced", "In cinemas", "Released"];

/// The key of the minimum availability option.
pub const MINIMUM_AVAILABILITY: &str = "minimum-availability";

/// The film a request names: its TMDb id, or its IMDb id to look up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilmId {
    Tmdb(i64),
    Imdb(String),
}

pub fn film_id(ids: &[(IdKind, String)]) -> Result<FilmId, Error> {
    if let Some(id) = common::find_id(ids, IdKind::Tmdb, &["movie"]) {
        return Ok(FilmId::Tmdb(id));
    }
    if let Some(id) = common::imdb_id(ids) {
        return Ok(FilmId::Imdb(id));
    }
    Err(Error::BadInput(
        "Radarr needs the film's TMDb or IMDb id, and this title has neither.".into(),
    ))
}

/// What a request sets `minimumAvailability` to: its own choice, else the
/// connection's, else `released`.
pub fn minimum_availability(option: Option<&str>, default: Option<&str>) -> Result<String, Error> {
    let wanted = option.or(default).unwrap_or("released");
    AVAILABILITIES
        .iter()
        .find(|a| a.eq_ignore_ascii_case(wanted))
        .map(|a| a.to_string())
        .ok_or_else(|| {
            Error::BadInput(format!(
                "`{wanted}` isn't a minimum availability; use announced, inCinemas or released."
            ))
        })
}

/// The fields of a movie resource the plugin decides on.
#[derive(Debug, Clone, PartialEq)]
pub struct Movie {
    pub id: i64,
    pub tmdb_id: i64,
    pub title_slug: Option<String>,
    pub monitored: bool,
    pub has_file: bool,
    /// Past its minimum availability, so Radarr will grab it.
    pub is_available: bool,
}

impl Movie {
    pub fn read(value: &Value) -> Option<Self> {
        let id = value.get("id")?.as_i64().filter(|id| *id > 0)?;
        Some(Self {
            id,
            tmdb_id: value.get("tmdbId").and_then(Value::as_i64).unwrap_or(0),
            title_slug: value
                .get("titleSlug")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            monitored: flag(value, "monitored"),
            has_file: flag(value, "hasFile"),
            is_available: flag(value, "isAvailable"),
        })
    }

    pub fn reference(&self) -> Ref {
        Ref::new("movie", self.id).with("tmdb", self.tmdb_id)
    }

    /// The film's page in Radarr: v3 links by title slug, later versions'
    /// slug is the TMDb id.
    pub fn url(&self, site: &str) -> String {
        match &self.title_slug {
            Some(slug) => format!("{site}/movie/{slug}"),
            None => format!("{site}/movie/{}", self.tmdb_id),
        }
    }
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// The film in a `GET movie?tmdbId=` answer. Older Radarr ignores the
/// filter and lists every film, so match the id here too.
pub fn existing(list: &Value, tmdb_id: i64) -> Option<Value> {
    match list {
        Value::Array(items) => items
            .iter()
            .find(|m| m.get("tmdbId").and_then(Value::as_i64) == Some(tmdb_id))
            .cloned(),
        Value::Object(_) if list.get("tmdbId").and_then(Value::as_i64) == Some(tmdb_id) => {
            Some(list.clone())
        }
        _ => None,
    }
}

/// The TMDb id a `movie/lookup/imdb` answer names.
pub fn looked_up_tmdb(lookup: &Value) -> Option<i64> {
    let item = match lookup {
        Value::Array(items) => items.first()?,
        other => other,
    };
    item.get("tmdbId")?.as_i64().filter(|id| *id > 0)
}

/// What to POST to add a film, built on Radarr's own lookup of it so every
/// field it expects is there.
pub fn new_movie(
    lookup: &Value,
    placement: &Placement,
    minimum_availability: &str,
    search: bool,
) -> Result<Value, Error> {
    let mut body = match lookup {
        Value::Array(items) => items.first().cloned(),
        Value::Object(_) => Some(lookup.clone()),
        _ => None,
    }
    .filter(Value::is_object)
    .ok_or(Error::NotFound)?;
    let Some(fields) = body.as_object_mut() else {
        return Err(Error::NotFound);
    };
    fields.insert("qualityProfileId".into(), json!(placement.profile_id));
    fields.insert("rootFolderPath".into(), json!(placement.root_folder));
    fields.insert("monitored".into(), json!(true));
    fields.insert("minimumAvailability".into(), json!(minimum_availability));
    fields.insert("tags".into(), json!(placement.tags));
    fields.insert(
        "addOptions".into(),
        json!({ "searchForMovie": search, "monitor": "movieOnly" }),
    );
    Ok(body)
}

/// What adopting a film Radarr already has changes: monitoring it if it
/// isn't, and searching only then (a monitored film is already being
/// looked for, and its profile and folder are someone else's choice).
#[derive(Debug, Clone, PartialEq)]
pub struct Adoption {
    /// The resource to PUT back, when it changes.
    pub put: Option<Value>,
    pub search: bool,
}

pub fn adopt(movie: &Value, search_now: bool) -> Adoption {
    if flag(movie, "monitored") {
        return Adoption {
            put: None,
            search: false,
        };
    }
    let mut put = movie.clone();
    put["monitored"] = json!(true);
    Adoption {
        put: Some(put),
        search: search_now && !flag(movie, "hasFile"),
    }
}

/// The resource to PUT to make a film Radarr has what an updated request
/// asks for, and whether its folder moves; `None` when it already is. The
/// film is monitored again, as the request still wants it.
pub fn revise(
    movie: &Value,
    amendment: &common::Amendment,
    minimum_availability: Option<&str>,
) -> Option<(Value, bool)> {
    let (mut put, mut moved, mut changed) = match common::amend(movie, amendment) {
        Some((put, moved)) => (put, moved, true),
        None => (movie.clone(), false, false),
    };
    if !flag(&put, "monitored") {
        put["monitored"] = json!(true);
        changed = true;
    }
    if let Some(availability) = minimum_availability
        && put.get("minimumAvailability").and_then(Value::as_str) != Some(availability)
    {
        put["minimumAvailability"] = json!(availability);
        changed = true;
    }
    if !changed {
        moved = false;
    }
    changed.then_some((put, moved))
}

/// The resource to PUT to stop acquiring a film, or `None` when it's
/// already unmonitored. Files stay.
pub fn unmonitor(movie: &Value) -> Option<Value> {
    if !flag(movie, "monitored") {
        return None;
    }
    let mut put = movie.clone();
    put["monitored"] = json!(false);
    Some(put)
}

/// Queue items of one film, from an answer that may hold others.
pub fn queue_for(queue: &Value, movie_id: i64) -> Value {
    Value::Array(
        common::array(queue)
            .filter(|i| {
                i.get("movieId")
                    .and_then(Value::as_i64)
                    .is_none_or(|m| m == movie_id)
                    && i.get("movie")
                        .and_then(|m| m.get("id"))
                        .and_then(Value::as_i64)
                        .is_none_or(|m| m == movie_id)
            })
            .cloned()
            .collect(),
    )
}

/// Whether the state of these downloads depends on Radarr's
/// `autoRedownloadFailed`: only when all of them failed.
pub fn needs_redownload_setting(downloads: &[Download]) -> bool {
    !downloads.is_empty() && downloads.iter().all(|d| d.failed)
}

/// A film's state from its resource and its queue.
pub fn status(
    site: &str,
    movie: &Movie,
    downloads: Vec<Download>,
    redownloads_failed: bool,
) -> Status {
    let mut progress = None;
    let mut message = None;
    let state = if movie.has_file {
        State::Available
    } else if let Some((state, p, m)) = downloads_state(&downloads, redownloads_failed) {
        progress = p;
        message = m;
        state
    } else if !movie.monitored {
        message = Some("Radarr isn't monitoring it.".into());
        State::Submitted
    } else if !movie.is_available {
        State::AwaitingRelease
    } else {
        State::Searching
    };
    Status {
        upstream_ref: movie.reference().to_string(),
        state,
        progress,
        downloads,
        message,
        complete_seasons: Vec::new(),
        upstream_url: Some(movie.url(site)),
    }
}

/// The state of a film Radarr no longer has.
pub fn missing(reference: &str) -> Status {
    Status {
        upstream_ref: reference.to_string(),
        state: State::Missing,
        progress: None,
        downloads: Vec::new(),
        message: Some("Radarr no longer has this film.".into()),
        complete_seasons: Vec::new(),
        upstream_url: None,
    }
}

/// What `describe` reports of a Radarr connection.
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
    pub minimum_availability: Option<String>,
}

/// `describe` from `system/status`, `qualityprofile`, `rootfolder` and `tag`.
pub fn describe(
    system: &Value,
    profiles: &Value,
    folders: &Value,
    tags: &Value,
    defaults: &Defaults,
) -> Result<Described, Error> {
    let version = common::check_app(system, "Radarr")?;
    let profiles = common::profile_choices(profiles);
    let root_folders = common::root_choices(folders);
    let tags = common::tag_choices(tags);
    let mut warnings = common::default_warnings(
        "Radarr",
        &profiles,
        &root_folders,
        &tags,
        defaults.profile.as_deref(),
        defaults.root_folder.as_deref(),
        &defaults.tags,
    );
    if let Err(Error::BadInput(message)) =
        minimum_availability(None, defaults.minimum_availability.as_deref())
    {
        warnings.push(message);
    }
    let mut options = common::placement_options(
        "Radarr",
        &profiles,
        &root_folders,
        &tags,
        defaults.profile.as_deref(),
        defaults.root_folder.as_deref(),
        &defaults.tags,
    );
    let default_availability =
        minimum_availability(None, defaults.minimum_availability.as_deref()).ok();
    options.push(OptionField {
        key: MINIMUM_AVAILABILITY,
        label: "Minimum availability",
        description: Some("How far along a film's release is before Radarr grabs it."),
        kind: OptionKind::Choice,
        choices: AVAILABILITIES
            .iter()
            .zip(AVAILABILITY_LABELS)
            .map(|(value, label)| OptionChoice {
                value: value.to_string(),
                label: label.into(),
                detail: None,
                is_default: default_availability.as_deref() == Some(*value),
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
    use crate::common::{ItemState, downloads};

    const MOVIE: &str = include_str!("../fixtures/movie.json");
    const LOOKUP: &str = include_str!("../fixtures/lookup_tmdb.json");
    const QUEUE: &str = include_str!("../fixtures/queue_details.json");
    const SYSTEM: &str = include_str!("../fixtures/system_status.json");
    const PROFILES: &str = include_str!("../fixtures/qualityprofile.json");
    const FOLDERS: &str = include_str!("../fixtures/rootfolder.json");
    const TAGS: &str = include_str!("../fixtures/tag.json");

    fn parse(text: &str) -> Value {
        serde_json::from_str(text).expect("fixture parses")
    }

    #[test]
    fn an_update_monitors_again_and_changes_what_it_names() {
        let mut movie = parse(MOVIE);
        movie["monitored"] = json!(false);
        let (put, moved) =
            revise(&movie, &common::Amendment::default(), Some("inCinemas")).expect("changes");
        assert!(!moved);
        assert_eq!(put["monitored"], true);
        assert_eq!(put["minimumAvailability"], "inCinemas");
        assert_eq!(put["customField"]["kept"], "by read-modify-write");
        assert_eq!(
            revise(
                &parse(MOVIE),
                &common::Amendment::default(),
                Some("released")
            ),
            None
        );
    }

    #[test]
    fn film_ids_prefer_tmdb() {
        let ids = vec![
            (IdKind::Imdb, "tt0133093".to_string()),
            (IdKind::Tmdb, "movie/603".to_string()),
        ];
        assert_eq!(film_id(&ids), Ok(FilmId::Tmdb(603)));
        assert_eq!(
            film_id(&ids[..1]),
            Ok(FilmId::Imdb("tt0133093".to_string()))
        );
        assert!(matches!(
            film_id(&[(IdKind::Tmdb, "tv/1399".to_string())]),
            Err(Error::BadInput(_))
        ));
    }

    #[test]
    fn minimum_availability_validates() {
        assert_eq!(minimum_availability(None, None).as_deref(), Ok("released"));
        assert_eq!(
            minimum_availability(Some("incinemas"), Some("announced")).as_deref(),
            Ok("inCinemas")
        );
        assert!(minimum_availability(None, Some("tba")).is_err());
    }

    #[test]
    fn reads_a_movie_resource() {
        let movie = Movie::read(&parse(MOVIE)).expect("movie");
        assert_eq!(movie.id, 12);
        assert_eq!(movie.tmdb_id, 603);
        assert!(movie.monitored && !movie.has_file && movie.is_available);
        assert_eq!(movie.reference().to_string(), "movie/12;tmdb=603");
        assert_eq!(
            movie.url("http://nas:7878"),
            "http://nas:7878/movie/the-matrix-1999"
        );
    }

    #[test]
    fn existing_matches_the_tmdb_id_even_unfiltered() {
        let all = json!([{"id": 1, "tmdbId": 11}, {"id": 12, "tmdbId": 603}]);
        assert_eq!(existing(&all, 603).and_then(|m| m["id"].as_i64()), Some(12));
        assert_eq!(existing(&all, 999), None);
        assert_eq!(existing(&json!([]), 603), None);
    }

    #[test]
    fn new_movie_keeps_the_lookup_and_sets_placement() {
        let placement = Placement {
            profile_id: 4,
            root_folder: "/movies".into(),
            tags: vec![3],
        };
        let body = new_movie(&parse(LOOKUP), &placement, "inCinemas", true).expect("body");
        assert_eq!(body["qualityProfileId"], 4);
        assert_eq!(body["rootFolderPath"], "/movies");
        assert_eq!(body["monitored"], true);
        assert_eq!(body["minimumAvailability"], "inCinemas");
        assert_eq!(body["tags"], json!([3]));
        assert_eq!(
            body["addOptions"],
            json!({"searchForMovie": true, "monitor": "movieOnly"})
        );
        // Lookup fields Radarr needs to add it pass through.
        assert_eq!(body["titleSlug"], "the-matrix-1999");
        assert_eq!(body["images"][0]["coverType"], "poster");
        assert_eq!(
            new_movie(&json!([]), &placement, "released", true),
            Err(Error::NotFound)
        );
    }

    #[test]
    fn adopting_monitors_and_searches_only_an_unmonitored_film() {
        let monitored = parse(MOVIE);
        assert_eq!(
            adopt(&monitored, true),
            Adoption {
                put: None,
                search: false
            }
        );
        let mut unmonitored = monitored.clone();
        unmonitored["monitored"] = json!(false);
        let adoption = adopt(&unmonitored, true);
        let put = adoption.put.expect("changes");
        assert!(adoption.search);
        assert_eq!(put["monitored"], true);
        // Unmodelled fields and the existing profile survive the write.
        assert_eq!(put["qualityProfileId"], monitored["qualityProfileId"]);
        assert_eq!(put["customField"], monitored["customField"]);
        assert_eq!(put["collection"], monitored["collection"]);
        assert!(!adopt(&unmonitored, false).search);
        let mut with_file = unmonitored.clone();
        with_file["hasFile"] = json!(true);
        assert!(!adopt(&with_file, true).search);
    }

    #[test]
    fn unmonitoring_keeps_everything_else() {
        let movie = parse(MOVIE);
        let put = unmonitor(&movie).expect("changes");
        assert_eq!(put["monitored"], false);
        assert_eq!(put["movieFile"], movie["movieFile"]);
        assert_eq!(put["customField"], movie["customField"]);
        assert_eq!(unmonitor(&put), None);
    }

    #[test]
    fn queue_details_become_downloads() {
        let queue = queue_for(&parse(QUEUE), 12);
        let downloads = downloads(&queue);
        assert_eq!(downloads.len(), 2);
        let first = &downloads[0];
        assert_eq!(first.state, ItemState::Downloading);
        assert_eq!(first.size_bytes, Some(8_000_000_000));
        assert_eq!(first.remaining_bytes, Some(2_000_000_000));
        assert!((first.progress - 0.75).abs() < 1e-6);
        assert_eq!(first.eta_seconds, Some(754));
        assert_eq!(downloads[1].state, ItemState::Importing);
        assert_eq!(
            downloads[1].message.as_deref(),
            Some("No files found are eligible for import")
        );
        let movie = Movie::read(&parse(MOVIE)).expect("movie");
        let status = status("http://nas:7878", &movie, downloads, true);
        assert_eq!(status.state, State::Downloading);
        let progress = status.progress.expect("sizes known");
        assert!((progress - 14.0 / 16.0).abs() < 1e-6, "{progress}");
    }

    /// The state table: a film's flags and its queue in, a state out.
    #[test]
    fn state_table() {
        let movie = |monitored, has_file, is_available| Movie {
            id: 12,
            tmdb_id: 603,
            title_slug: None,
            monitored,
            has_file,
            is_available,
        };
        let item = |status: &str, tracked: &str| {
            json!({"downloadId": "x", "title": "t", "size": 100.0, "sizeleft": 50.0,
                   "status": status, "trackedDownloadState": tracked})
        };
        let cases: Vec<(Movie, Value, bool, State)> = vec![
            (movie(true, true, true), json!([]), true, State::Available),
            (movie(false, true, true), json!([]), true, State::Available),
            (movie(true, false, true), json!([]), true, State::Searching),
            (
                movie(true, false, false),
                json!([]),
                true,
                State::AwaitingRelease,
            ),
            (movie(false, false, true), json!([]), true, State::Submitted),
            (
                movie(true, false, true),
                json!([item("downloading", "downloading")]),
                true,
                State::Downloading,
            ),
            (
                movie(true, false, true),
                json!([item("queued", "downloading")]),
                true,
                State::Queued,
            ),
            (
                movie(true, false, true),
                json!([item("paused", "downloading")]),
                true,
                State::Queued,
            ),
            (
                movie(true, false, true),
                json!([item("completed", "importPending")]),
                true,
                State::Importing,
            ),
            (
                movie(true, false, true),
                json!([item("completed", "importBlocked")]),
                true,
                State::Importing,
            ),
            (
                movie(true, false, true),
                json!([item("failed", "failed")]),
                false,
                State::Failed,
            ),
            (
                movie(true, false, true),
                json!([item("failed", "failedPending")]),
                true,
                State::Searching,
            ),
            (
                movie(true, false, true),
                json!([item("completed", "ignored")]),
                true,
                State::Searching,
            ),
        ];
        for (index, (movie, queue, redownload, expected)) in cases.into_iter().enumerate() {
            let got = status("http://r", &movie, downloads(&queue), redownload).state;
            assert_eq!(got, expected, "case {index}");
        }
    }

    #[test]
    fn redownload_setting_matters_only_when_everything_failed() {
        let failed = downloads(&json!([{"downloadId": "a", "status": "failed"}]));
        assert!(needs_redownload_setting(&failed));
        let mixed = downloads(&json!([
            {"downloadId": "a", "status": "failed"},
            {"downloadId": "b", "status": "downloading"}
        ]));
        assert!(!needs_redownload_setting(&mixed));
        assert!(!needs_redownload_setting(&[]));
    }

    #[test]
    fn describes_a_connection() {
        let defaults = Defaults {
            profile: Some("HD-1080p".into()),
            root_folder: Some("/movies".into()),
            tags: vec!["requested".into()],
            minimum_availability: Some("released".into()),
        };
        let described = describe(
            &parse(SYSTEM),
            &parse(PROFILES),
            &parse(FOLDERS),
            &parse(TAGS),
            &defaults,
        )
        .expect("describes");
        assert_eq!(described.version.as_deref(), Some("5.14.0.9383"));
        let [profiles, folders, tags, availability] = &described.options[..] else {
            panic!("four options: {:?}", described.options);
        };
        assert_eq!(profiles.choices.len(), 2);
        assert_eq!(
            profiles.choices[1].detail.as_deref(),
            Some("Cutoff WEB 1080p")
        );
        assert_eq!(folders.key, common::ROOT_FOLDER);
        assert_eq!(folders.choices[0].value, "/movies/");
        assert!(
            folders.choices[0].is_default,
            "the trailing slash is ignored"
        );
        assert_eq!(tags.choices[1].label, "kids");
        assert_eq!(availability.key, MINIMUM_AVAILABILITY);
        assert_eq!(
            availability
                .choices
                .iter()
                .filter(|c| c.is_default)
                .map(|c| c.value.as_str())
                .collect::<Vec<_>>(),
            ["released"]
        );
        assert_eq!(
            described.warnings,
            vec!["Radarr can't reach the root folder `/movies-old`."]
        );

        let bare = describe(
            &parse(SYSTEM),
            &parse(PROFILES),
            &parse(FOLDERS),
            &parse(TAGS),
            &Defaults {
                tags: vec!["missing".into()],
                minimum_availability: Some("whenever".into()),
                ..Defaults::default()
            },
        )
        .expect("describes");
        assert_eq!(bare.warnings.len(), 5, "{:?}", bare.warnings);

        let sonarr = json!({"appName": "Sonarr", "version": "4.0.0"});
        assert!(describe(&sonarr, &json!([]), &json!([]), &json!([]), &defaults).is_err());
    }
}
