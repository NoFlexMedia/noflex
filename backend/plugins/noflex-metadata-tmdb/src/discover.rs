// SPDX-License-Identifier: AGPL-3.0-only
//
// TMDb discovery: lists of titles outside the library, filtered browsing
// and the choices a filter offers, a title's details with its seasons, one
// season's episodes, and a person. Pure like `api`:
// URLs and bytes in, plain structs out; the guest module maps these onto
// the WIT `discovery` types.
//
// Images are named by handles (`kind:/file.jpg`) that `image.fetch-candidate`
// serves beside the JSON handles of `api::CandidateHandle`. A handle carries
// only a kind and a CDN file name, so whatever a client sends back can only
// ever fetch an image from TMDb's CDN.

use serde::Deserialize;

use crate::api::{
    API_BASE, ContentRatings, IdKind, Named, ReleaseDates, TmdbId, cdn_file_path, image_url, json,
    names, non_empty, percent_encode, year_from_date,
};

/// The most titles TMDb counts in a list; past it, it reports one more.
const TMDB_COUNT_CAP: u32 = 20_000;
/// TMDb serves no page past this one of any list.
pub const MAX_PAGE: u32 = 500;
/// Items per page of a list TMDb answers whole (a person's credits, a
/// collection), matching its own paging.
const PAGE_SIZE: usize = 20;
const MAX_CAST: usize = 20;
const MAX_CREW: usize = 20;
/// TMDb's genre ids, shared by films and series where they overlap.
const ANIMATION: u64 = 16;
const NEWS: u64 = 10763;
const TALK: u64 = 10767;

/// The two kinds of title TMDb lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Movie,
    Series,
}

impl Kind {
    fn path(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "tv",
        }
    }

    fn id(self, id: u64) -> TmdbId {
        match self {
            Self::Movie => TmdbId::Movie(id),
            Self::Series => TmdbId::Series(id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Day,
    Week,
}

/// The lists TMDb pages itself.
#[derive(Debug, Clone, PartialEq)]
pub enum List {
    Trending(Window),
    Popular,
    Upcoming,
    NowShowing,
    TopRated,
    Recommended(u64),
    Similar(u64),
    Search(String),
    /// `/discover`, narrowed by a filter.
    Filtered(Box<Filter>),
}

/// How a filtered list is ordered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Popularity,
    Rating,
    ReleaseDate,
    Title,
}

/// The WIT's `title-filter`, with ids as TMDb's numbers in text.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filter {
    pub genres: Vec<String>,
    pub all_genres: bool,
    pub studios: Vec<String>,
    pub networks: Vec<String>,
    pub keywords: Vec<String>,
    pub services: Vec<String>,
    pub released_from: Option<String>,
    pub released_to: Option<String>,
    pub min_rating: Option<f32>,
    pub min_votes: Option<u32>,
    pub min_runtime: Option<u32>,
    pub max_runtime: Option<u32>,
    pub original_language: Option<String>,
    pub sort: Sort,
    pub ascending: bool,
}

/// Something a filter can name, in WIT `choice` shape.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub image: Option<String>,
}

/// One title in a list, in WIT `discover-item` shape.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Item {
    pub series: bool,
    pub ids: Vec<(IdKind, String)>,
    pub title: String,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub overview: Option<String>,
    pub poster: Option<String>,
    pub backdrop: Option<String>,
    pub popularity: Option<f32>,
    pub rating: Option<f32>,
    pub genres: Vec<String>,
    pub original_language: Option<String>,
    pub credit: Option<String>,
    /// TMDb's genre ids, which pick a genre's backdrop; the WIT carries
    /// only names.
    pub genre_ids: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub items: Vec<Item>,
    pub page: u32,
    pub total_pages: u32,
    pub total_results: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Person {
    pub name: String,
    pub role: Option<String>,
    /// TMDb's id for them; `person/{id}` as an external id.
    pub id: Option<u64>,
    /// The photo's CDN file path, for the image hook's `person/{id}` answers.
    pub profile: Option<String>,
    pub photo: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Episode {
    pub season: u32,
    pub episode: u32,
    pub title: String,
    pub air_date: Option<String>,
    pub runtime_ms: Option<i64>,
    pub overview: Option<String>,
    pub still: Option<String>,
    pub ids: Vec<(IdKind, String)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Season {
    pub number: u32,
    pub title: String,
    pub air_date: Option<String>,
    pub episode_count: u32,
    /// How many have aired, when the series' last aired episode says.
    pub aired_count: Option<u32>,
    pub poster: Option<String>,
    pub overview: Option<String>,
    pub episodes: Vec<Episode>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Collection {
    pub id: u64,
    pub name: String,
    pub overview: Option<String>,
    pub poster: Option<String>,
    pub backdrop: Option<String>,
    pub parts: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Details {
    pub item: Item,
    pub tagline: Option<String>,
    pub runtime_ms: Option<i64>,
    pub status: Option<String>,
    pub certification: Option<String>,
    pub studios: Vec<String>,
    pub cast: Vec<Person>,
    pub crew: Vec<Person>,
    pub seasons: Vec<Season>,
    /// The film's collection as its details name it; its parts take
    /// [`collection_url`].
    pub collection: Option<Collection>,
    pub next_air_date: Option<String>,
    pub anime: bool,
    pub trailer_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PersonDetails {
    pub person: Person,
    pub imdb: Option<String>,
    pub biography: Option<String>,
    pub birthday: Option<String>,
    pub deathday: Option<String>,
    pub place_of_birth: Option<String>,
    pub known_for: Option<String>,
}

// ---- image handles --------------------------------------------------------

/// The images discovery names, each with the CDN sizes it is served at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Art {
    Poster,
    Backdrop,
    Still,
    Photo,
    /// A studio's or network's logo, in its own colours.
    Logo,
    /// A streaming service's app icon, in its own colours.
    Icon,
}

impl Art {
    const ALL: [Self; 6] = [
        Self::Poster,
        Self::Backdrop,
        Self::Still,
        Self::Photo,
        Self::Logo,
        Self::Icon,
    ];

    fn prefix(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Backdrop => "backdrop",
            Self::Still => "still",
            Self::Photo => "photo",
            Self::Logo => "logo",
            Self::Icon => "icon",
        }
    }

    /// A picker-sized rendition, then the full one. A backdrop's original
    /// can run to 4K and several megabytes, more than any screen browsing
    /// it needs.
    fn sizes(self) -> (&'static str, &'static str) {
        match self {
            Self::Poster => ("w342", "original"),
            Self::Backdrop => ("w300", "w1280"),
            Self::Still => ("w300", "original"),
            Self::Photo => ("w185", "original"),
            // In their own colours: the host measures how light each is
            // and clients pick a tile to match. The CDN's sized renditions
            // are PNGs, even of an SVG original.
            Self::Logo => ("w300", "w500"),
            Self::Icon => ("w154", "w300"),
        }
    }
}

/// A discovery image handle, `{kind}:{CDN file path}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handle {
    pub art: Art,
    pub path: String,
}

impl Handle {
    /// The handle naming `path` (as TMDb gives it) as `art`; none for an
    /// empty or unexpected path.
    fn of(art: Art, path: Option<String>) -> Option<String> {
        let path = non_empty(path)?;
        cdn_file_path(&path).then(|| format!("{}:{path}", art.prefix()))
    }

    /// # Errors
    /// Anything a [`Handle::of`] didn't make, so a crafted handle can't
    /// name another host or path.
    pub fn decode(handle: &str) -> Result<Self, String> {
        let bad = || "tmdb: bad image handle".to_string();
        let (prefix, path) = handle.split_once(':').ok_or_else(bad)?;
        let art = Art::ALL
            .into_iter()
            .find(|art| art.prefix() == prefix)
            .ok_or_else(bad)?;
        if !cdn_file_path(path) {
            return Err(bad());
        }
        Ok(Self {
            art,
            path: path.to_string(),
        })
    }

    pub fn url(&self, preview: bool) -> String {
        let (small, full) = self.art.sizes();
        image_url(if preview { small } else { full }, &self.path)
    }
}

// ---- requests -------------------------------------------------------------

/// `language` as TMDb takes it (`en-US`), when it looks like a BCP 47 tag.
pub fn language(tag: Option<&str>) -> Option<String> {
    let tag = tag?.trim();
    let plain = (2..=20).contains(&tag.len())
        && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    plain.then(|| tag.to_string())
}

/// `url` with `name=value` added to its query.
fn param(mut url: String, name: &str, value: impl std::fmt::Display) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    url.push_str(&format!("{sep}{name}={value}"));
    url
}

fn with_language(url: String, language: Option<&str>) -> String {
    match language {
        Some(language) => param(url, "language", language),
        None => url,
    }
}

/// `region` as TMDb takes it (`US`), when it is one.
pub fn region(code: Option<&str>) -> Option<String> {
    let code = code?.trim();
    (code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()))
        .then(|| code.to_ascii_uppercase())
}

/// TMDb's ids are numbers; anything else names nothing of TMDb's and
/// would only reach its query string.
fn numeric(ids: &[String]) -> Vec<&str> {
    ids.iter()
        .map(|id| id.trim())
        .filter(|id| !id.is_empty() && id.len() <= 12 && id.bytes().all(|b| b.is_ascii_digit()))
        .collect()
}

/// A `YYYY-MM-DD` date, the only form TMDb's date filters take.
fn date(value: Option<&String>) -> Option<&str> {
    let value = value?.trim();
    let b = value.as_bytes();
    (b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()))
    .then_some(value)
}

/// TMDb ranks a title one person gave 10 above every classic, so sorting
/// by rating without a floor of its own asks for this many votes.
const RATING_SORT_MIN_VOTES: u32 = 100;

/// `/discover` for `filter`: its query parameters, in a fixed order.
fn discover_path(kind: Kind, filter: &Filter, region: Option<&str>) -> String {
    let mut url = format!("discover/{}?include_adult=false", kind.path());
    let mut add = |name: &str, value: &str| {
        url.push_str(&format!("&{name}={value}"));
    };
    let direction = if filter.ascending { "asc" } else { "desc" };
    let sort = match (filter.sort, kind) {
        (Sort::Popularity, _) => "popularity",
        (Sort::Rating, _) => "vote_average",
        (Sort::ReleaseDate, Kind::Movie) => "primary_release_date",
        (Sort::ReleaseDate, Kind::Series) => "first_air_date",
        (Sort::Title, Kind::Movie) => "title",
        (Sort::Title, Kind::Series) => "name",
    };
    add("sort_by", &format!("{sort}.{direction}"));
    let genres = numeric(&filter.genres);
    if !genres.is_empty() {
        let joined = genres.join(if filter.all_genres { "," } else { "|" });
        add("with_genres", &percent_encode(&joined));
    }
    for (name, ids) in [
        ("with_companies", &filter.studios),
        ("with_keywords", &filter.keywords),
    ] {
        let ids = numeric(ids);
        if !ids.is_empty() {
            add(name, &percent_encode(&ids.join("|")));
        }
    }
    if kind == Kind::Series {
        let networks = numeric(&filter.networks);
        if !networks.is_empty() {
            add("with_networks", &percent_encode(&networks.join("|")));
        }
    }
    let services = numeric(&filter.services);
    if !services.is_empty() {
        add("with_watch_providers", &percent_encode(&services.join("|")));
        add("watch_region", region.unwrap_or("US"));
    }
    let (from, to) = (
        date(filter.released_from.as_ref()),
        date(filter.released_to.as_ref()),
    );
    // A film's first release anywhere: its regional dates include every
    // re-release, so a 2024 window would bring back Coraline. Upcoming and
    // in-cinema lists are where the region counts.
    let field = match kind {
        Kind::Series => "first_air_date",
        Kind::Movie => "primary_release_date",
    };
    if let Some(from) = from {
        add(&format!("{field}.gte"), from);
    }
    if let Some(to) = to {
        add(&format!("{field}.lte"), to);
    }
    if let Some(rating) = filter.min_rating.filter(|r| *r > 0.0 && *r <= 10.0) {
        add("vote_average.gte", &format!("{rating:.1}"));
    }
    let votes = filter
        .min_votes
        .filter(|v| *v > 0)
        .or((filter.sort == Sort::Rating && !filter.ascending).then_some(RATING_SORT_MIN_VOTES));
    if let Some(votes) = votes {
        add("vote_count.gte", &votes.to_string());
    }
    if let Some(min) = filter.min_runtime.filter(|m| *m > 0) {
        add("with_runtime.gte", &min.to_string());
    }
    if let Some(max) = filter.max_runtime {
        add("with_runtime.lte", &max.to_string());
    }
    if let Some(language) = filter
        .original_language
        .as_deref()
        .map(str::trim)
        .filter(|l| (2..=3).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase()))
    {
        add("with_original_language", language);
    }
    url
}

/// One page of `list` (1-based, at most [`MAX_PAGE`]); none for an empty
/// search. `region` places upcoming and in-cinema films, and a filter's
/// streaming services.
pub fn list_url(
    kind: Kind,
    list: &List,
    page: u32,
    language: Option<&str>,
    region: Option<&str>,
) -> Option<String> {
    let k = kind.path();
    let mut regional = false;
    let path = match (list, kind) {
        (List::Trending(Window::Day), _) => format!("trending/{k}/day"),
        (List::Trending(Window::Week), _) => format!("trending/{k}/week"),
        (List::Popular, _) => format!("{k}/popular"),
        (List::Upcoming, Kind::Movie) => {
            regional = true;
            "movie/upcoming".into()
        }
        (List::Upcoming, Kind::Series) => "tv/on_the_air".into(),
        (List::NowShowing, Kind::Movie) => {
            regional = true;
            "movie/now_playing".into()
        }
        (List::NowShowing, Kind::Series) => "tv/airing_today".into(),
        (List::TopRated, _) => format!("{k}/top_rated"),
        (List::Recommended(id), _) => format!("{k}/{id}/recommendations"),
        (List::Similar(id), _) => format!("{k}/{id}/similar"),
        (List::Search(text), _) => {
            let text = text.trim();
            if text.is_empty() {
                return None;
            }
            format!(
                "search/{k}?query={}&include_adult=false",
                percent_encode(text)
            )
        }
        (List::Filtered(filter), _) => discover_path(kind, filter, region),
    };
    let mut url = param(
        format!("{API_BASE}/{path}"),
        "page",
        page.clamp(1, MAX_PAGE),
    );
    if regional && let Some(region) = region {
        url = param(url, "region", region);
    }
    Some(with_language(url, language))
}

/// One genre's most popular titles, for a backdrop to show it by.
pub fn genre_titles_url(kind: Kind, genre: u64) -> String {
    format!(
        "{API_BASE}/discover/{}?include_adult=false&sort_by=popularity.desc&with_genres={genre}&page=1",
        kind.path()
    )
}

pub fn genres_url(kind: Kind, language: Option<&str>) -> String {
    with_language(format!("{API_BASE}/genre/{}/list", kind.path()), language)
}

/// The streaming services TMDb's watch data (JustWatch) knows in `region`.
pub fn services_url(kind: Kind, region: &str, language: Option<&str>) -> String {
    with_language(
        format!(
            "{API_BASE}/watch/providers/{}?watch_region={region}",
            kind.path()
        ),
        language,
    )
}

pub fn languages_url() -> String {
    format!("{API_BASE}/configuration/languages")
}

pub fn regions_url(language: Option<&str>) -> String {
    with_language(format!("{API_BASE}/watch/providers/regions"), language)
}

/// What a filter's text search looks through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    Company,
    Keyword,
    Network,
}

impl Lookup {
    fn path(self) -> &'static str {
        match self {
            Self::Company => "company",
            Self::Keyword => "keyword",
            Self::Network => "network",
        }
    }
}

/// Companies or keywords whose names match `text`. TMDb can't search
/// networks; [`NETWORKS`] stands in.
pub fn search_names_url(what: Lookup, text: &str) -> Option<String> {
    let text = text.trim();
    (what != Lookup::Network && !text.is_empty()).then(|| {
        format!(
            "{API_BASE}/search/{}?query={}&page=1",
            what.path(),
            percent_encode(text)
        )
    })
}

/// One company, keyword or network by its TMDb number.
pub fn named_url(what: Lookup, id: &str) -> Option<String> {
    let id = id.trim();
    (!id.is_empty() && id.len() <= 12 && id.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{API_BASE}/{}/{id}", what.path()))
}

/// Everything the person is credited on, films and series alike.
pub fn person_credits_url(person: u64, language: Option<&str>) -> String {
    with_language(
        format!("{API_BASE}/person/{person}/combined_credits"),
        language,
    )
}

pub fn collection_url(collection: u64, language: Option<&str>) -> String {
    with_language(format!("{API_BASE}/collection/{collection}"), language)
}

/// A title's details with what `parse_details` reads appended. Trailers
/// in the viewer's language come with English and language-free ones,
/// which most titles have only.
pub fn details_url(kind: Kind, id: u64, language: Option<&str>) -> String {
    let append = match kind {
        Kind::Movie => "credits,videos,release_dates,external_ids",
        Kind::Series => "credits,videos,content_ratings,external_ids",
    };
    let url = format!(
        "{API_BASE}/{}/{id}?append_to_response={append}",
        kind.path()
    );
    match language {
        Some(language) => {
            let primary = language.split('-').next().unwrap_or(language);
            param(
                param(url, "language", language),
                "include_video_language",
                format!("{primary},en,null"),
            )
        }
        None => url,
    }
}

pub fn season_url(series: u64, season: u32, language: Option<&str>) -> String {
    with_language(format!("{API_BASE}/tv/{series}/season/{season}"), language)
}

pub fn person_url(person: u64, language: Option<&str>) -> String {
    with_language(
        format!("{API_BASE}/person/{person}?append_to_response=external_ids"),
        language,
    )
}

/// The number in a `collection/{id}` external id.
pub fn collection_id(value: &str) -> Option<u64> {
    value.trim().strip_prefix("collection/")?.parse().ok()
}

// ---- response shapes ------------------------------------------------------

#[derive(Debug, Deserialize)]
struct RawItem {
    id: u64,
    media_type: Option<String>,
    title: Option<String>,
    name: Option<String>,
    original_title: Option<String>,
    original_name: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    popularity: Option<f32>,
    vote_average: Option<f32>,
    vote_count: Option<u64>,
    #[serde(default)]
    genre_ids: Vec<u64>,
    original_language: Option<String>,
    character: Option<String>,
    job: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawPage {
    #[serde(default)]
    page: u32,
    #[serde(default)]
    total_pages: u32,
    total_results: Option<u32>,
    #[serde(default)]
    results: Vec<RawItem>,
}

#[derive(Debug, Default, Deserialize)]
struct RawGenre {
    id: u64,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct RawCredit {
    id: Option<u64>,
    #[serde(default)]
    name: String,
    character: Option<String>,
    job: Option<String>,
    profile_path: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawCredits {
    #[serde(default)]
    cast: Vec<RawCredit>,
    #[serde(default)]
    crew: Vec<RawCredit>,
}

#[derive(Debug, Default, Deserialize)]
struct RawVideo {
    #[serde(default)]
    site: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    key: String,
}

#[derive(Debug, Default, Deserialize)]
struct RawVideos {
    #[serde(default)]
    results: Vec<RawVideo>,
}

#[derive(Debug, Default, Deserialize)]
struct RawExternalIds {
    imdb_id: Option<String>,
    tvdb_id: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RawEpisode {
    #[serde(default)]
    episode_number: u32,
    #[serde(default)]
    season_number: u32,
    #[serde(default)]
    name: String,
    air_date: Option<String>,
    runtime: Option<i64>,
    overview: Option<String>,
    still_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawSeason {
    #[serde(default)]
    season_number: u32,
    #[serde(default)]
    name: String,
    overview: Option<String>,
    air_date: Option<String>,
    episode_count: Option<u32>,
    poster_path: Option<String>,
    #[serde(default)]
    episodes: Vec<RawEpisode>,
}

#[derive(Debug, Deserialize)]
struct RawCollection {
    id: u64,
    #[serde(default)]
    name: String,
    overview: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    #[serde(default)]
    parts: Vec<RawItem>,
}

#[derive(Debug, Deserialize)]
struct RawDetails {
    id: u64,
    title: Option<String>,
    name: Option<String>,
    original_title: Option<String>,
    original_name: Option<String>,
    release_date: Option<String>,
    first_air_date: Option<String>,
    overview: Option<String>,
    tagline: Option<String>,
    poster_path: Option<String>,
    backdrop_path: Option<String>,
    popularity: Option<f32>,
    vote_average: Option<f32>,
    vote_count: Option<u64>,
    #[serde(default)]
    genres: Vec<RawGenre>,
    original_language: Option<String>,
    #[serde(default)]
    origin_country: Vec<String>,
    runtime: Option<i64>,
    #[serde(default)]
    episode_run_time: Vec<i64>,
    last_episode_to_air: Option<RawEpisode>,
    next_episode_to_air: Option<RawEpisode>,
    status: Option<String>,
    imdb_id: Option<String>,
    #[serde(default)]
    production_companies: Vec<Named>,
    #[serde(default)]
    networks: Vec<Named>,
    #[serde(default)]
    created_by: Vec<RawCredit>,
    #[serde(default)]
    credits: RawCredits,
    #[serde(default)]
    videos: RawVideos,
    #[serde(default)]
    release_dates: ReleaseDates,
    #[serde(default)]
    content_ratings: ContentRatings,
    #[serde(default)]
    external_ids: RawExternalIds,
    #[serde(default)]
    seasons: Vec<RawSeason>,
    belongs_to_collection: Option<RawCollection>,
}

#[derive(Debug, Deserialize)]
struct RawPerson {
    id: u64,
    #[serde(default)]
    name: String,
    biography: Option<String>,
    birthday: Option<String>,
    deathday: Option<String>,
    place_of_birth: Option<String>,
    known_for_department: Option<String>,
    profile_path: Option<String>,
    imdb_id: Option<String>,
    #[serde(default)]
    external_ids: RawExternalIds,
}

#[derive(Debug, Deserialize)]
struct RawCombinedCredits {
    #[serde(default)]
    cast: Vec<RawItem>,
    #[serde(default)]
    crew: Vec<RawItem>,
}

// ---- parsing --------------------------------------------------------------

/// TMDb's English genre names: list results carry only ids. Details carry
/// names in the language asked for.
fn genre_name(id: u64) -> Option<&'static str> {
    Some(match id {
        28 => "Action",
        12 => "Adventure",
        16 => "Animation",
        35 => "Comedy",
        80 => "Crime",
        99 => "Documentary",
        18 => "Drama",
        10751 => "Family",
        14 => "Fantasy",
        36 => "History",
        27 => "Horror",
        10402 => "Music",
        9648 => "Mystery",
        10749 => "Romance",
        878 => "Science Fiction",
        10770 => "TV Movie",
        53 => "Thriller",
        10752 => "War",
        37 => "Western",
        10759 => "Action & Adventure",
        10762 => "Kids",
        10763 => "News",
        10764 => "Reality",
        10765 => "Sci-Fi & Fantasy",
        10766 => "Soap",
        10767 => "Talk",
        10768 => "War & Politics",
        _ => return None,
    })
}

/// TMDb reports a title nobody has rated as an average of 0.
fn rating(average: Option<f32>, votes: Option<u64>) -> Option<f32> {
    average.filter(|a| *a > 0.0 && votes != Some(0))
}

fn imdb(value: Option<String>) -> Option<String> {
    non_empty(value).filter(|v| v.starts_with("tt"))
}

fn item(kind: Kind, raw: RawItem) -> Option<Item> {
    let series = kind == Kind::Series;
    let (title, original, date) = if series {
        (raw.name, raw.original_name, raw.first_air_date)
    } else {
        (raw.title, raw.original_title, raw.release_date)
    };
    let title = non_empty(title)?;
    let date = non_empty(date);
    Some(Item {
        series,
        ids: vec![(IdKind::Tmdb, kind.id(raw.id).path())],
        original_title: non_empty(original).filter(|o| *o != title),
        title,
        year: date.as_deref().and_then(year_from_date),
        release_date: date,
        overview: non_empty(raw.overview),
        poster: Handle::of(Art::Poster, raw.poster_path),
        backdrop: Handle::of(Art::Backdrop, raw.backdrop_path),
        popularity: raw.popularity,
        rating: rating(raw.vote_average, raw.vote_count),
        genres: raw
            .genre_ids
            .iter()
            .filter_map(|id| genre_name(*id).map(str::to_string))
            .collect(),
        original_language: non_empty(raw.original_language),
        credit: None,
        genre_ids: raw.genre_ids,
    })
}

/// A list page. `upcoming` orders it soonest first, since TMDb ranks its
/// upcoming films by popularity; undated titles go last.
///
/// # Errors
/// The body is not a list page.
pub fn parse_page(kind: Kind, body: &[u8], upcoming: bool) -> Result<Page, String> {
    let raw: RawPage = json(body, "list")?;
    let mut items: Vec<Item> = raw
        .results
        .into_iter()
        .filter_map(|r| item(kind, r))
        .collect();
    if upcoming {
        items.sort_by(|a, b| {
            (a.release_date.is_none(), &a.release_date)
                .cmp(&(b.release_date.is_none(), &b.release_date))
        });
    }
    Ok(Page {
        items,
        page: raw.page.max(1),
        total_pages: raw.total_pages.min(MAX_PAGE),
        // TMDb stops counting at 20 000 and says 20 001; "20,001 titles"
        // would be a number nobody counted.
        total_results: raw.total_results.filter(|n| *n <= TMDB_COUNT_CAP),
    })
}

/// Page `page` (1-based) of a list TMDb answers whole.
pub fn paginate(items: &[Item], page: u32) -> Page {
    let total_pages = items.len().div_ceil(PAGE_SIZE).max(1);
    let page = (page.max(1) as usize).min(total_pages);
    Page {
        items: items
            .iter()
            .skip((page - 1) * PAGE_SIZE)
            .take(PAGE_SIZE)
            .cloned()
            .collect(),
        page: page as u32,
        total_pages: total_pages as u32,
        total_results: Some(items.len() as u32),
    }
}

/// Every `kind` title a person is credited on, most popular first, one
/// entry per title with each of their roles on it ("Neo", or "Director,
/// Producer"). Talk-show and news appearances, and series where they
/// only appear as themselves, are left out: they'd bury the work.
///
/// # Errors
/// The body is not a `combined_credits` response.
pub fn parse_person_credits(kind: Kind, body: &[u8]) -> Result<Vec<Item>, String> {
    let raw: RawCombinedCredits = json(body, "credits")?;
    let wanted = kind.path();
    let mut out: Vec<Item> = Vec::new();
    for entry in raw.cast.into_iter().chain(raw.crew) {
        if entry.media_type.as_deref() != Some(wanted) {
            continue;
        }
        let role = non_empty(entry.character.clone()).or_else(|| non_empty(entry.job.clone()));
        if kind == Kind::Series {
            let appearance = entry.genre_ids.iter().any(|g| matches!(*g, TALK | NEWS))
                || role
                    .as_deref()
                    .is_some_and(|r| matches!(r, "Self" | "Himself" | "Herself"));
            if appearance {
                continue;
            }
        }
        let id = entry.id;
        if let Some(existing) = out.iter_mut().find(|i| i.ids[0].1 == kind.id(id).path()) {
            if let Some(role) = role {
                existing.credit = Some(match existing.credit.take() {
                    Some(credit) if credit.split(", ").any(|c| c == role) => credit,
                    Some(credit) => format!("{credit}, {role}"),
                    None => role,
                });
            }
            continue;
        }
        if let Some(mut item) = item(kind, entry) {
            item.credit = role;
            out.push(item);
        }
    }
    out.sort_by(|a, b| {
        b.popularity
            .unwrap_or(0.0)
            .total_cmp(&a.popularity.unwrap_or(0.0))
    });
    Ok(out)
}

fn collection(raw: RawCollection) -> Collection {
    let mut parts: Vec<Item> = raw
        .parts
        .into_iter()
        .filter_map(|p| item(Kind::Movie, p))
        .collect();
    parts.sort_by(|a, b| {
        (a.release_date.is_none(), &a.release_date)
            .cmp(&(b.release_date.is_none(), &b.release_date))
    });
    Collection {
        id: raw.id,
        name: raw.name,
        overview: non_empty(raw.overview),
        poster: Handle::of(Art::Poster, raw.poster_path),
        backdrop: Handle::of(Art::Backdrop, raw.backdrop_path),
        parts,
    }
}

/// A collection with its films in release order.
///
/// # Errors
/// The body is not a collection.
pub fn parse_collection(body: &[u8]) -> Result<Collection, String> {
    json(body, "collection").map(collection)
}

fn person(raw: RawCredit, role: Option<String>) -> Option<Person> {
    let name = non_empty(Some(raw.name))?;
    Some(Person {
        name,
        role,
        id: raw.id,
        photo: Handle::of(Art::Photo, raw.profile_path.clone()),
        profile: non_empty(raw.profile_path),
    })
}

/// The jobs worth a line on a title's page, as TMDb names them.
fn notable_job(job: &str) -> bool {
    matches!(
        job,
        "Director"
            | "Screenplay"
            | "Writer"
            | "Story"
            | "Novel"
            | "Producer"
            | "Original Music Composer"
            | "Director of Photography"
    )
}

fn episode(series: u64, raw: RawEpisode) -> Episode {
    let id = TmdbId::Episode {
        series,
        season: raw.season_number,
        episode: raw.episode_number,
    };
    Episode {
        season: raw.season_number,
        episode: raw.episode_number,
        title: raw.name,
        air_date: non_empty(raw.air_date),
        runtime_ms: raw.runtime.filter(|r| *r > 0).map(|r| r * 60_000),
        overview: non_empty(raw.overview),
        still: Handle::of(Art::Still, raw.still_path),
        ids: vec![(IdKind::Tmdb, id.path())],
    }
}

fn season(series: u64, raw: RawSeason) -> Season {
    let episodes: Vec<Episode> = raw
        .episodes
        .into_iter()
        .map(|e| episode(series, e))
        .collect();
    Season {
        number: raw.season_number,
        title: raw.name,
        air_date: non_empty(raw.air_date),
        episode_count: raw.episode_count.unwrap_or(episodes.len() as u32),
        aired_count: None,
        poster: Handle::of(Art::Poster, raw.poster_path),
        overview: non_empty(raw.overview),
        episodes,
    }
}

/// How many of `season`'s episodes have aired, from the series' last aired
/// episode: all of a season before it, none after. Specials air out of
/// order, and a season numbered past its own count numbers its episodes
/// across the series, so neither's is known.
fn aired_count(season: &Season, last_aired: Option<(u32, u32)>) -> Option<u32> {
    let (last_season, last_episode) = last_aired?;
    let count = season.episode_count;
    match season.number {
        0 => None,
        n if n < last_season => (count > 0).then_some(count),
        n if n == last_season => (last_episode <= count).then_some(last_episode),
        _ => Some(0),
    }
}

/// A title's details from its [`details_url`] response. A film's
/// collection comes without its parts; seasons come without episodes.
///
/// # Errors
/// The body is not a details response.
pub fn parse_details(kind: Kind, body: &[u8]) -> Result<Details, String> {
    let raw: RawDetails = json(body, "details")?;
    let series = kind == Kind::Series;
    let last_aired = raw
        .last_episode_to_air
        .as_ref()
        .map(|e| (e.season_number, e.episode_number));
    let (title, original, date) = if series {
        (raw.name, raw.original_name, raw.first_air_date)
    } else {
        (raw.title, raw.original_title, raw.release_date)
    };
    let title = non_empty(title).unwrap_or_default();
    let date = non_empty(date);
    let mut ids = vec![(IdKind::Tmdb, kind.id(raw.id).path())];
    if let Some(imdb) = imdb(raw.imdb_id).or(imdb(raw.external_ids.imdb_id)) {
        ids.push((IdKind::Imdb, imdb));
    }
    if series && let Some(tvdb) = raw.external_ids.tvdb_id {
        ids.push((IdKind::Tvdb, format!("series/{tvdb}")));
    }
    let genre_ids: Vec<u64> = raw.genres.iter().map(|g| g.id).collect();
    let anime = genre_ids.contains(&ANIMATION)
        && (raw.original_language.as_deref() == Some("ja")
            || raw.origin_country.iter().any(|c| c == "JP"));
    let mut studios = names(raw.networks);
    for studio in names(raw.production_companies) {
        if !studios.contains(&studio) {
            studios.push(studio);
        }
    }
    let runtime = raw
        .runtime
        .or(raw.episode_run_time.first().copied())
        .or(raw.last_episode_to_air.and_then(|e| e.runtime))
        .filter(|r| *r > 0);
    let cast = raw
        .credits
        .cast
        .into_iter()
        .filter_map(|c| {
            let role = non_empty(c.character.clone());
            person(c, role)
        })
        .take(MAX_CAST)
        .collect();
    let mut crew: Vec<Person> = Vec::new();
    let creators = raw
        .created_by
        .into_iter()
        .map(|c| (c, "Creator".to_string()));
    let jobs = raw.credits.crew.into_iter().filter_map(|c| {
        let job = c.job.clone().filter(|j| notable_job(j))?;
        Some((c, job))
    });
    for (credit, job) in creators.chain(jobs) {
        if crew.len() == MAX_CREW {
            break;
        }
        let seen = crew
            .iter()
            .any(|p| p.id == credit.id && p.role.as_deref() == Some(&job));
        if !seen && let Some(p) = person(credit, Some(job)) {
            crew.push(p);
        }
    }
    let trailer_url = raw
        .videos
        .results
        .into_iter()
        .find(|v| {
            v.site == "YouTube"
                && v.kind == "Trailer"
                && !v.key.is_empty()
                && v.key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .map(|v| format!("https://www.youtube.com/watch?v={}", v.key));
    Ok(Details {
        item: Item {
            series,
            ids,
            original_title: non_empty(original).filter(|o| *o != title),
            title,
            year: date.as_deref().and_then(year_from_date),
            release_date: date,
            overview: non_empty(raw.overview),
            poster: Handle::of(Art::Poster, raw.poster_path),
            backdrop: Handle::of(Art::Backdrop, raw.backdrop_path),
            popularity: raw.popularity,
            rating: rating(raw.vote_average, raw.vote_count),
            genres: raw
                .genres
                .into_iter()
                .map(|g| g.name)
                .filter(|n| !n.trim().is_empty())
                .collect(),
            original_language: non_empty(raw.original_language),
            credit: None,
            genre_ids,
        },
        tagline: non_empty(raw.tagline),
        runtime_ms: runtime.map(|r| r * 60_000),
        status: non_empty(raw.status),
        certification: if series {
            raw.content_ratings.certification()
        } else {
            raw.release_dates.certification()
        },
        studios,
        cast,
        crew,
        seasons: raw
            .seasons
            .into_iter()
            .map(|s| {
                let mut season = season(raw.id, s);
                season.aired_count = aired_count(&season, last_aired);
                season
            })
            .collect(),
        collection: raw
            .belongs_to_collection
            .filter(|_| !series)
            .map(collection),
        next_air_date: raw.next_episode_to_air.and_then(|e| non_empty(e.air_date)),
        anime,
        trailer_url,
    })
}

/// One season with its episodes, from a [`season_url`] response.
///
/// # Errors
/// The body is not a season.
pub fn parse_season(series: u64, body: &[u8]) -> Result<Season, String> {
    json(body, "season").map(|raw| season(series, raw))
}

/// A person from a [`person_url`] response.
///
/// # Errors
/// The body is not a person.
pub fn parse_person(body: &[u8]) -> Result<PersonDetails, String> {
    let raw: RawPerson = json(body, "person")?;
    Ok(PersonDetails {
        person: Person {
            name: raw.name,
            role: None,
            id: Some(raw.id),
            photo: Handle::of(Art::Photo, raw.profile_path.clone()),
            profile: non_empty(raw.profile_path),
        },
        imdb: non_empty(raw.imdb_id)
            .or(raw.external_ids.imdb_id)
            .filter(|v| v.starts_with("nm")),
        biography: non_empty(raw.biography),
        birthday: non_empty(raw.birthday),
        deathday: non_empty(raw.deathday),
        place_of_birth: non_empty(raw.place_of_birth),
        known_for: non_empty(raw.known_for_department),
    })
}

// ---- choices --------------------------------------------------------------

/// Studios to browse by before anything is typed: TMDb ids, names and
/// logo paths, as of December 2026. A logo TMDb has since replaced shows
/// its name instead.
pub const STUDIOS: &[(u64, &str, &str)] = &[
    (
        2,
        "Walt Disney Pictures",
        "/wdrCwmRnLFJhEoH8GSfymY85KHT.png",
    ),
    (
        127928,
        "20th Century Studios",
        "/h0rjX5vjW5r8yEnUBStFarjcLT4.png",
    ),
    (34, "Sony Pictures", "/xAb1o9HrSvKBo9mnXC8fJKDNu00.png"),
    (
        174,
        "Warner Bros. Pictures",
        "/zhD3hhtKB5qyv7ZeL4uLpNxgMVU.png",
    ),
    (33, "Universal Pictures", "/8lvHyhjr8oUKOOy2dKXoALWKdp0.png"),
    (4, "Paramount Pictures", "/jay6WcMgagAklUt7i9Euwj1pzTF.png"),
    (3, "Pixar", "/1TjvGVDMYsj6JBxOAkUHpPEwLf7.png"),
    (
        521,
        "DreamWorks Animation",
        "/3BPX5VGBov8SDqTV7wC1L1xShAS.png",
    ),
    (420, "Marvel Studios", "/mIkZDuulwMPzESbzF9lg3rD8CcO.png"),
    (9993, "DC Entertainment", "/2Tc1P3Ac8M479naPp1kYT3izLS5.png"),
    (1, "Lucasfilm Ltd.", "/tlVSws0RvvtPBwViUyOFAO0vcQS.png"),
    (41077, "A24", "/1ZXsGaFPgrgS6ZZGS37AqD5uU12.png"),
    (10342, "Studio Ghibli", "/uFuxPEZRUcBTEiYIxjHJq62Vr77.png"),
    (
        3172,
        "Blumhouse Productions",
        "/rzKluDcRkIwHZK2pHsiT667A2Kw.png",
    ),
];

/// Networks to browse by, and all a network search looks through: TMDb has
/// no network search. As of December 2026.
pub const NETWORKS: &[(u64, &str, &str)] = &[
    (213, "Netflix", "/wwemzKWzjKYJFfCeiB57q3r4Bcm.png"),
    (2739, "Disney+", "/1edZOYAfoyZyZ3rklNSiUpXX30Q.png"),
    (1024, "Prime Video", "/w7HfLNm9CWwRmAMU58udl2L7We7.png"),
    (2552, "Apple TV", "/bngHRFi794mnMq34gfVcm9nDxN1.png"),
    (49, "HBO", "/tuomPhY2UtuPTqqFnKMVHvSb724.png"),
    (3186, "HBO Max", "/nmU0UMDJB3dRRQSTUqawzF2Od1a.png"),
    (453, "Hulu", "/pqUTCleNUiTLAVlelGxUgWn1ELh.png"),
    (4330, "Paramount+", "/fi83B1oztoS47xxcemFdPMhIzK.png"),
    (3353, "Peacock", "/gIAcGTjKKr0KOHL5s4O36roJ8p7.png"),
    (1112, "Crunchyroll", "/qqyXcZlJQKlRmAD1TCKV7mGLQlt.png"),
    (174, "AMC", "/pmvRmATOCaDykE6JrVoeYxlFHw3.png"),
    (88, "FX", "/aexGjtcs42DgRtZh7zOxayiry4J.png"),
    (67, "Showtime", "/257LvQnSLHJAWf6rtJjJbxRkJhL.png"),
    (318, "STARZ", "/qx3Y9LCaK4mq1ykFuDIfjshlo3U.png"),
    (4, "BBC One", "/uJjcCg3O4DMEjM0xtno9OWFciRP.png"),
    (2, "ABC", "/2uy2ZWcplrSObIyt4x0Y9rkG6qO.png"),
    (6, "NBC", "/cm111bsDVlYaC1foL0itvEI4yLG.png"),
    (16, "CBS", "/wju8KhOUsR5y4bH9p3Jc50hhaLO.png"),
    (19, "FOX", "/1DSpHrWyOORkL9N2QHX7Adt31mQ.png"),
    (64, "Discovery", "/tmttRFo2OiXQD0EHMxxlw8EzUuZ.png"),
    (65, "History", "/9fGgdJz17aBX7dOyfHJtsozB7bf.png"),
    (30, "USA Network", "/g1e0H0Ka97IG5SyInMXdJkHGKiH.png"),
    (77, "Syfy", "/iYfrkobwDhTOFJ4AXYPSLIEeaAT.png"),
    (56, "Cartoon Network", "/c5OC6oVCg6QP4eqzW6XIq17CQjI.png"),
    (80, "Adult Swim", "/tHZPHOLc6iF27G34cAZGPsMtMSy.png"),
    (13, "Nickelodeon", "/aYkLXz4dxHgOrFNH7Jv7Cpy56Ms.png"),
    (47, "Comedy Central", "/6ooPjtXufjsoskdJqj6pxuvHEno.png"),
];

/// A curated table as choices.
pub fn curated(table: &[(u64, &str, &str)]) -> Vec<Choice> {
    table
        .iter()
        .map(|(id, name, logo)| Choice {
            id: id.to_string(),
            name: (*name).to_string(),
            image: Handle::of(Art::Logo, Some((*logo).to_string())),
        })
        .collect()
}

/// The choices whose names contain `text`, ignoring case, those starting
/// with it first.
pub fn matching(choices: Vec<Choice>, text: &str) -> Vec<Choice> {
    let text = text.trim().to_lowercase();
    let mut out: Vec<(bool, Choice)> = choices
        .into_iter()
        .filter_map(|c| {
            let name = c.name.to_lowercase();
            name.contains(&text).then(|| (!name.starts_with(&text), c))
        })
        .collect();
    out.sort_by_key(|(later, _)| *later);
    out.into_iter().map(|(_, c)| c).collect()
}

#[derive(Debug, Deserialize)]
struct RawGenres {
    #[serde(default)]
    genres: Vec<RawGenre>,
}

/// A kind's genres in TMDb's order, named in the language asked for.
///
/// # Errors
/// The body is not a genre list.
pub fn parse_genres(body: &[u8]) -> Result<Vec<Choice>, String> {
    let raw: RawGenres = json(body, "genres")?;
    Ok(raw
        .genres
        .into_iter()
        .filter(|g| !g.name.trim().is_empty())
        .map(|g| Choice {
            id: g.id.to_string(),
            name: g.name,
            image: None,
        })
        .collect())
}

/// Gives each genre a backdrop from the most popular of `titles` (most
/// popular first) carrying it, no two genres the same one. Returns the
/// genres left without one.
pub fn genre_backdrops(genres: &mut [Choice], titles: &[Item]) -> Vec<u64> {
    let mut used: Vec<String> = genres.iter().filter_map(|g| g.image.clone()).collect();
    let mut missing = Vec::new();
    for genre in genres.iter_mut().filter(|g| g.image.is_none()) {
        let Ok(id) = genre.id.parse::<u64>() else {
            continue;
        };
        let pick = titles.iter().find_map(|t| {
            let backdrop = t.backdrop.as_deref()?;
            (t.genre_ids.contains(&id) && !used.iter().any(|u| u == backdrop)).then_some(backdrop)
        });
        match pick {
            Some(backdrop) => {
                used.push(backdrop.to_string());
                genre.image = Some(backdrop.to_string());
            }
            None => missing.push(id),
        }
    }
    missing
}

#[derive(Debug, Deserialize)]
struct RawService {
    provider_id: u64,
    #[serde(default)]
    provider_name: String,
    logo_path: Option<String>,
    display_priority: Option<u32>,
    #[serde(default)]
    display_priorities: std::collections::HashMap<String, u32>,
}

#[derive(Debug, Deserialize)]
struct RawServices {
    #[serde(default)]
    results: Vec<RawService>,
}

/// A region's streaming services, those it shows most prominently first.
///
/// # Errors
/// The body is not a watch provider list.
pub fn parse_services(body: &[u8], region: &str) -> Result<Vec<Choice>, String> {
    let raw: RawServices = json(body, "watch providers")?;
    let mut services: Vec<(u32, RawService)> = raw
        .results
        .into_iter()
        .filter(|s| !s.provider_name.trim().is_empty())
        .map(|s| {
            let rank = s
                .display_priorities
                .get(region)
                .copied()
                .or(s.display_priority)
                .unwrap_or(u32::MAX);
            (rank, s)
        })
        .collect();
    services.sort_by_key(|(rank, _)| *rank);
    Ok(services
        .into_iter()
        .map(|(_, s)| Choice {
            id: s.provider_id.to_string(),
            name: s.provider_name,
            image: Handle::of(Art::Icon, s.logo_path),
        })
        .collect())
}

#[derive(Debug, Deserialize)]
struct RawLanguage {
    #[serde(default)]
    iso_639_1: String,
    #[serde(default)]
    english_name: String,
    #[serde(default)]
    name: String,
}

/// Every original language TMDb knows, by English name, without its
/// "No Language" placeholder.
///
/// # Errors
/// The body is not a language list.
pub fn parse_languages(body: &[u8]) -> Result<Vec<Choice>, String> {
    let raw: Vec<RawLanguage> = json(body, "languages")?;
    let mut out: Vec<Choice> = raw
        .into_iter()
        .filter(|l| l.iso_639_1.len() == 2 && l.iso_639_1 != "xx")
        .map(|l| Choice {
            name: if l.english_name.trim().is_empty() {
                l.name
            } else {
                l.english_name
            },
            id: l.iso_639_1,
            image: None,
        })
        .filter(|l| !l.name.trim().is_empty())
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[derive(Debug, Deserialize)]
struct RawRegion {
    #[serde(default)]
    iso_3166_1: String,
    #[serde(default)]
    english_name: String,
}

#[derive(Debug, Deserialize)]
struct RawRegions {
    #[serde(default)]
    results: Vec<RawRegion>,
}

/// The regions TMDb's watch data covers, by English name.
///
/// # Errors
/// The body is not a region list.
pub fn parse_regions(body: &[u8]) -> Result<Vec<Choice>, String> {
    let raw: RawRegions = json(body, "regions")?;
    let mut out: Vec<Choice> = raw
        .results
        .into_iter()
        .filter(|r| r.iso_3166_1.len() == 2 && !r.english_name.trim().is_empty())
        .map(|r| Choice {
            id: r.iso_3166_1,
            name: r.english_name,
            image: None,
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[derive(Debug, Deserialize)]
struct RawNamed {
    id: u64,
    #[serde(default)]
    name: String,
    logo_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawNamedPage {
    #[serde(default)]
    results: Vec<RawNamed>,
}

fn named(raw: RawNamed) -> Option<Choice> {
    let name = non_empty(Some(raw.name))?;
    Some(Choice {
        id: raw.id.to_string(),
        name,
        image: Handle::of(Art::Logo, raw.logo_path),
    })
}

/// A company or keyword search's first page, as TMDb ranks it.
///
/// # Errors
/// The body is not a search page.
pub fn parse_named_search(body: &[u8]) -> Result<Vec<Choice>, String> {
    let raw: RawNamedPage = json(body, "search")?;
    Ok(raw.results.into_iter().filter_map(named).collect())
}

/// One company, keyword or network.
///
/// # Errors
/// The body is not one.
pub fn parse_named(body: &[u8]) -> Result<Option<Choice>, String> {
    json(body, "name").map(named)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRENDING: &[u8] = include_bytes!("../fixtures/discover_trending_movie_week.json");
    const ON_THE_AIR: &[u8] = include_bytes!("../fixtures/discover_tv_on_the_air.json");
    const MOVIE: &[u8] = include_bytes!("../fixtures/discover_movie_603.json");
    const SERIES: &[u8] = include_bytes!("../fixtures/discover_tv_1399.json");
    const ANIME: &[u8] = include_bytes!("../fixtures/discover_tv_37854_anime.json");
    const SEASON: &[u8] = include_bytes!("../fixtures/discover_tv_1399_season_1.json");
    const PERSON: &[u8] = include_bytes!("../fixtures/discover_person_6384.json");
    const CREDITS: &[u8] = include_bytes!("../fixtures/discover_person_6384_credits.json");
    const COLLECTION: &[u8] = include_bytes!("../fixtures/discover_collection_2344.json");

    const FILTERED: &[u8] = include_bytes!("../fixtures/discover_movie_filtered.json");
    const GENRES: &[u8] = include_bytes!("../fixtures/discover_genres_movie.json");
    const SERVICES_GB: &[u8] = include_bytes!("../fixtures/discover_providers_tv_gb.json");
    const LANGUAGES: &[u8] = include_bytes!("../fixtures/discover_languages.json");
    const REGIONS: &[u8] = include_bytes!("../fixtures/discover_regions.json");
    const COMPANIES: &[u8] = include_bytes!("../fixtures/discover_search_company_pixar.json");
    const KEYWORDS: &[u8] = include_bytes!("../fixtures/discover_search_keyword_time_travel.json");
    const COMPANY: &[u8] = include_bytes!("../fixtures/discover_company_420.json");
    const KEYWORD: &[u8] = include_bytes!("../fixtures/discover_keyword_4379.json");

    fn filtered(kind: Kind, filter: Filter, region: Option<&str>) -> String {
        list_url(kind, &List::Filtered(Box::new(filter)), 2, None, region).unwrap()
    }

    #[test]
    fn a_filter_names_tmdbs_discover_parameters() {
        let filter = Filter {
            genres: vec!["878".into(), "28".into()],
            all_genres: true,
            studios: vec!["420".into(), "2".into()],
            networks: vec!["213".into()],
            keywords: vec!["4379".into()],
            services: vec!["8".into(), "9".into()],
            released_from: Some("2020-01-01".into()),
            released_to: Some("2024-12-31".into()),
            min_rating: Some(7.5),
            min_votes: Some(50),
            min_runtime: Some(90),
            max_runtime: Some(150),
            original_language: Some("en".into()),
            sort: Sort::ReleaseDate,
            ascending: true,
        };
        assert_eq!(
            filtered(Kind::Movie, filter.clone(), Some("GB")),
            "https://api.themoviedb.org/3/discover/movie?include_adult=false\
             &sort_by=primary_release_date.asc&with_genres=878%2C28\
             &with_companies=420%7C2&with_keywords=4379\
             &with_watch_providers=8%7C9&watch_region=GB\
             &primary_release_date.gte=2020-01-01&primary_release_date.lte=2024-12-31\
             &vote_average.gte=7.5&vote_count.gte=50\
             &with_runtime.gte=90&with_runtime.lte=150\
             &with_original_language=en&page=2",
            "films ignore networks"
        );
        let series = filtered(
            Kind::Series,
            Filter {
                sort: Sort::Title,
                ..filter
            },
            None,
        );
        assert!(series.contains("/discover/tv?"));
        assert!(series.contains("&sort_by=name.asc"));
        assert!(series.contains("&with_networks=213"));
        assert!(
            series.contains("&watch_region=US"),
            "services need a region"
        );
        assert!(series.contains("&first_air_date.gte=2020-01-01"));
        assert!(!series.contains("&region="));
    }

    #[test]
    fn an_empty_filter_is_popularity_and_a_rating_sort_wants_votes() {
        assert_eq!(
            filtered(Kind::Series, Filter::default(), Some("US")),
            "https://api.themoviedb.org/3/discover/tv?include_adult=false&sort_by=popularity.desc&page=2"
        );
        let by_rating = Filter {
            sort: Sort::Rating,
            ..Filter::default()
        };
        assert!(filtered(Kind::Movie, by_rating.clone(), None).contains("&vote_count.gte=100"));
        let floor = Filter {
            min_votes: Some(5),
            ..by_rating
        };
        assert!(filtered(Kind::Movie, floor, None).contains("&vote_count.gte=5&"));
        let primary = Filter {
            released_from: Some("1999-03-31".into()),
            ..Filter::default()
        };
        assert!(
            filtered(Kind::Movie, primary, None).contains("&primary_release_date.gte=1999-03-31")
        );
    }

    #[test]
    fn a_filter_never_carries_what_isnt_tmdbs() {
        let hostile = Filter {
            genres: vec!["28&api_key=x".into(), " 12 ".into(), "".into()],
            studios: vec!["movie/603".into()],
            released_from: Some("2020-01-01&x=y".into()),
            released_to: Some("yesterday".into()),
            min_rating: Some(f32::NAN),
            original_language: Some("en&region=x".into()),
            ..Filter::default()
        };
        assert_eq!(
            filtered(Kind::Movie, hostile, None),
            "https://api.themoviedb.org/3/discover/movie?include_adult=false&sort_by=popularity.desc&with_genres=12&page=2"
        );
        assert_eq!(region(Some(" gb ")).as_deref(), Some("GB"));
        assert_eq!(region(Some("GBR")), None);
        assert_eq!(region(Some("G&")), None);
    }

    #[test]
    fn upcoming_films_count_the_regions_release() {
        assert_eq!(
            list_url(Kind::Movie, &List::Upcoming, 1, None, Some("DE")).unwrap(),
            "https://api.themoviedb.org/3/movie/upcoming?page=1&region=DE"
        );
        assert_eq!(
            list_url(Kind::Movie, &List::Popular, 1, None, Some("DE")).unwrap(),
            "https://api.themoviedb.org/3/movie/popular?page=1"
        );
    }

    #[test]
    fn a_filtered_page_says_how_many_titles_match() {
        let page = parse_page(Kind::Movie, FILTERED, false).unwrap();
        assert_eq!(page.total_results, Some(63));
        let uncounted = br#"{"page":1,"total_pages":500,"total_results":20001,"results":[]}"#;
        assert_eq!(
            parse_page(Kind::Movie, uncounted, false)
                .unwrap()
                .total_results,
            None
        );
        assert_eq!(page.total_pages, 4);
        assert!(page.items[0].genre_ids.contains(&878));
        assert_eq!(paginate(&page.items, 1).total_results, Some(4));
    }

    #[test]
    fn genres_take_distinct_backdrops_from_popular_titles() {
        let mut genres = parse_genres(GENRES).unwrap();
        assert_eq!(genres.len(), 19);
        assert_eq!(
            (genres[0].id.as_str(), genres[0].name.as_str()),
            ("28", "Action")
        );
        let titles = parse_page(Kind::Movie, FILTERED, false).unwrap().items;
        let missing = genre_backdrops(&mut genres, &titles);
        let action = genres.iter().find(|g| g.id == "28").unwrap();
        let science = genres.iter().find(|g| g.id == "878").unwrap();
        assert!(action.image.as_deref().unwrap().starts_with("backdrop:/"));
        assert_ne!(action.image, science.image, "no two genres share one");
        assert!(missing.contains(&37), "no western among them");
        assert_eq!(
            missing.len(),
            genres.iter().filter(|g| g.image.is_none()).count()
        );
    }

    #[test]
    fn a_regions_services_come_in_its_order_with_their_icons() {
        let services = parse_services(SERVICES_GB, "GB").unwrap();
        let names: Vec<&str> = services.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(&names[..3], ["Netflix", "Amazon Prime Video", "Apple TV"]);
        assert_eq!(services[0].id, "8");
        let icon = Handle::decode(services[0].image.as_deref().unwrap()).unwrap();
        assert_eq!(
            icon.url(true),
            "https://image.tmdb.org/t/p/w154/rK1KljqmbvO9HQa1PBFLILWah72.png"
        );
    }

    #[test]
    fn languages_and_regions_read_by_english_name() {
        let languages = parse_languages(LANGUAGES).unwrap();
        assert_eq!(languages[0].name, "English");
        assert!(languages.iter().all(|l| l.id != "xx"));
        assert!(languages.windows(2).all(|w| w[0].name <= w[1].name));
        let regions = parse_regions(REGIONS).unwrap();
        let ids: Vec<&str> = regions.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["DE", "JP", "GB", "US"]);
    }

    #[test]
    fn names_are_searched_or_looked_up_with_light_logos() {
        assert_eq!(
            search_names_url(Lookup::Company, "Pixar & co").unwrap(),
            "https://api.themoviedb.org/3/search/company?query=Pixar%20%26%20co&page=1"
        );
        assert_eq!(search_names_url(Lookup::Network, "netflix"), None);
        assert_eq!(search_names_url(Lookup::Keyword, " "), None);
        assert_eq!(
            named_url(Lookup::Network, "213").unwrap(),
            "https://api.themoviedb.org/3/network/213"
        );
        assert_eq!(named_url(Lookup::Company, "../movie/1"), None);

        let companies = parse_named_search(COMPANIES).unwrap();
        assert_eq!(
            (companies[0].id.as_str(), companies[0].name.as_str()),
            ("3", "Pixar")
        );
        let logo = Handle::decode(companies[0].image.as_deref().unwrap()).unwrap();
        assert_eq!(
            logo.url(true),
            "https://image.tmdb.org/t/p/w300/1TjvGVDMYsj6JBxOAkUHpPEwLf7.png"
        );
        let keywords = parse_named_search(KEYWORDS).unwrap();
        assert_eq!(keywords[0].name, "time travel");
        assert!(keywords.iter().all(|k| k.image.is_none()));
        assert_eq!(
            parse_named(COMPANY).unwrap().unwrap().name,
            "Marvel Studios"
        );
        assert_eq!(parse_named(KEYWORD).unwrap().unwrap().id, "4379");
    }

    #[test]
    fn curated_networks_are_searched_by_name() {
        let networks = curated(NETWORKS);
        assert!(networks.iter().all(|n| n.image.is_some()));
        let found = matching(networks, "max");
        assert_eq!(found[0].name, "HBO Max");
        let found = matching(curated(NETWORKS), "n");
        assert!(
            found[0].name.to_lowercase().starts_with('n'),
            "prefix matches first"
        );
        assert!(found.iter().any(|n| n.name == "Disney+"));
    }

    #[test]
    fn list_urls_follow_tmdb_paths() {
        let url =
            |kind, list: List, page| list_url(kind, &list, page, Some("de-DE"), None).unwrap();
        assert_eq!(
            url(Kind::Movie, List::Trending(Window::Week), 2),
            "https://api.themoviedb.org/3/trending/movie/week?page=2&language=de-DE"
        );
        assert_eq!(
            url(Kind::Series, List::Upcoming, 0),
            "https://api.themoviedb.org/3/tv/on_the_air?page=1&language=de-DE"
        );
        assert_eq!(
            url(Kind::Movie, List::NowShowing, 900),
            "https://api.themoviedb.org/3/movie/now_playing?page=500&language=de-DE"
        );
        assert_eq!(
            url(Kind::Series, List::NowShowing, 1),
            "https://api.themoviedb.org/3/tv/airing_today?page=1&language=de-DE"
        );
        assert_eq!(
            url(Kind::Series, List::Recommended(1399), 1),
            "https://api.themoviedb.org/3/tv/1399/recommendations?page=1&language=de-DE"
        );
        assert_eq!(
            list_url(
                Kind::Movie,
                &List::Search("Dune: Part Two".into()),
                1,
                None,
                None
            )
            .unwrap(),
            "https://api.themoviedb.org/3/search/movie?query=Dune%3A%20Part%20Two&include_adult=false&page=1"
        );
        assert_eq!(
            list_url(Kind::Movie, &List::Search("  ".into()), 1, None, None),
            None
        );
        assert_eq!(
            details_url(Kind::Movie, 603, Some("pt-BR")),
            "https://api.themoviedb.org/3/movie/603?append_to_response=credits,videos,release_dates,external_ids&language=pt-BR&include_video_language=pt,en,null"
        );
        assert_eq!(
            season_url(1399, 0, None),
            "https://api.themoviedb.org/3/tv/1399/season/0"
        );
        assert_eq!(
            person_credits_url(6384, Some("en")),
            "https://api.themoviedb.org/3/person/6384/combined_credits?language=en"
        );
        assert_eq!(
            person_url(6384, None),
            "https://api.themoviedb.org/3/person/6384?append_to_response=external_ids"
        );
        assert_eq!(language(Some("en-US")).as_deref(), Some("en-US"));
        assert_eq!(language(Some("en&api_key=x")), None);
        assert_eq!(collection_id("collection/2344"), Some(2344));
        assert_eq!(collection_id("movie/603"), None);
    }

    #[test]
    fn list_pages_name_titles_by_their_tmdb_paths() {
        let page = parse_page(Kind::Movie, TRENDING, false).unwrap();
        assert_eq!(page.page, 1);
        assert_eq!(page.total_pages, 500);
        assert_eq!(page.items.len(), 3);
        let first = &page.items[0];
        assert!(!first.series);
        assert!(first.ids[0].1.starts_with("movie/"));
        assert!(first.poster.as_deref().unwrap().starts_with("poster:/"));
        assert!(first.backdrop.as_deref().unwrap().starts_with("backdrop:/"));
        assert!(!first.genres.is_empty());
        assert!(first.year.is_some());

        let series = parse_page(Kind::Series, ON_THE_AIR, true).unwrap();
        assert!(
            series
                .items
                .iter()
                .all(|i| i.series && i.ids[0].1.starts_with("tv/"))
        );
        assert!(
            series
                .items
                .windows(2)
                .all(|w| w[0].release_date <= w[1].release_date)
        );
        assert!(parse_page(Kind::Movie, b"\"results\"", false).is_err());
    }

    #[test]
    fn a_film_has_its_people_trailer_and_collection() {
        let d = parse_details(Kind::Movie, MOVIE).unwrap();
        assert_eq!(d.item.title, "The Matrix");
        assert_eq!(
            d.item.ids,
            vec![
                (IdKind::Tmdb, "movie/603".to_string()),
                (IdKind::Imdb, "tt0133093".to_string())
            ]
        );
        assert_eq!(d.item.genres, ["Action", "Science Fiction"]);
        assert_eq!(d.runtime_ms, Some(136 * 60_000));
        assert_eq!(d.status.as_deref(), Some("Released"));
        assert_eq!(d.certification.as_deref(), Some("R"));
        assert_eq!(d.cast.len(), 3);
        assert_eq!(d.cast[0].name, "Keanu Reeves");
        assert_eq!(d.cast[0].role.as_deref(), Some("Neo"));
        assert_eq!(d.cast[0].id, Some(6384));
        assert!(d.cast[0].photo.as_deref().unwrap().starts_with("photo:/"));
        assert!(
            d.crew.iter().all(|p| p.role.as_deref() == Some("Director")),
            "the editor isn't notable"
        );
        assert_eq!(d.crew.len(), 2);
        // The first trailer, past the featurettes before it.
        assert!(
            d.trailer_url
                .as_deref()
                .unwrap()
                .starts_with("https://www.youtube.com/watch?v=")
        );
        let collection = d.collection.unwrap();
        assert_eq!(collection.id, 2344);
        assert_eq!(collection.name, "The Matrix Collection");
        assert!(collection.parts.is_empty());
        assert!(d.seasons.is_empty());
        assert!(!d.anime);
    }

    #[test]
    fn a_season_airs_up_to_the_series_last_aired_episode() {
        let season = |number, episode_count| Season {
            number,
            episode_count,
            ..Season::default()
        };
        let last = Some((2, 4));
        assert_eq!(aired_count(&season(1, 10), last), Some(10));
        assert_eq!(aired_count(&season(2, 10), last), Some(4));
        assert_eq!(aired_count(&season(3, 10), last), Some(0));
        assert_eq!(aired_count(&season(0, 5), last), None, "specials");
        assert_eq!(aired_count(&season(1, 0), last), None, "uncounted");
        assert_eq!(aired_count(&season(2, 10), None), None);
        assert_eq!(
            aired_count(&season(23, 30), Some((23, 1180))),
            None,
            "numbered across the series"
        );
    }

    #[test]
    fn a_series_has_seasons_creators_and_its_tvdb_id() {
        let d = parse_details(Kind::Series, SERIES).unwrap();
        assert_eq!(d.item.title, "Game of Thrones");
        assert!(d.item.series);
        assert!(
            d.item
                .ids
                .contains(&(IdKind::Tvdb, "series/121361".to_string()))
        );
        assert!(
            d.item
                .ids
                .contains(&(IdKind::Imdb, "tt0944947".to_string()))
        );
        assert_eq!(d.certification.as_deref(), Some("TV-MA"));
        assert_eq!(d.studios[0], "HBO");
        assert_eq!(d.crew[0].role.as_deref(), Some("Creator"));
        assert_eq!(d.seasons.len(), 3);
        assert_eq!(d.seasons[0].number, 0);
        assert!(d.seasons[1].episode_count > 0);
        assert!(d.seasons.iter().all(|s| s.episodes.is_empty()));
        assert_eq!(
            d.seasons.iter().map(|s| s.aired_count).collect::<Vec<_>>(),
            [None, Some(10), Some(10)],
            "seasons before the last aired episode's have aired whole"
        );
        assert_eq!(d.next_air_date, None);
        assert!(d.collection.is_none());
        assert!(!d.anime);

        let anime = parse_details(Kind::Series, ANIME).unwrap();
        assert!(anime.anime, "animation from Japan");
        assert_eq!(anime.next_air_date.as_deref(), Some("2026-12-14"));
        assert_eq!(anime.runtime_ms, Some(24 * 60_000));
    }

    #[test]
    fn a_season_lists_its_episodes_with_their_ids() {
        let s = parse_season(1399, SEASON).unwrap();
        assert_eq!(s.number, 1);
        assert_eq!(s.title, "Season 1");
        assert_eq!(s.episodes.len(), 2);
        assert_eq!(s.episode_count, 2);
        let first = &s.episodes[0];
        assert_eq!((first.season, first.episode), (1, 1));
        assert_eq!(first.title, "Winter Is Coming");
        assert_eq!(
            first.ids,
            [(IdKind::Tmdb, "tv/1399/season/1/episode/1".to_string())]
        );
        assert!(first.runtime_ms.is_some());
        assert!(first.still.as_deref().unwrap().starts_with("still:/"));
    }

    #[test]
    fn a_person_and_their_credits() {
        let p = parse_person(PERSON).unwrap();
        assert_eq!(p.person.name, "Keanu Reeves");
        assert_eq!(p.person.id, Some(6384));
        assert_eq!(p.imdb.as_deref(), Some("nm0000206"));
        assert_eq!(p.known_for.as_deref(), Some("Acting"));
        assert!(p.biography.is_some());

        let films = parse_person_credits(Kind::Movie, CREDITS).unwrap();
        assert_eq!(films[0].title, "The Matrix", "most popular first");
        assert_eq!(films[0].credit.as_deref(), Some("Neo"));
        assert!(films.windows(2).all(|w| w[0].popularity >= w[1].popularity));
        let directed = films.iter().find(|f| f.title == "Man of Tai Chi").unwrap();
        assert_eq!(directed.credit.as_deref(), Some("Director"));

        let series = parse_person_credits(Kind::Series, CREDITS).unwrap();
        let titles: Vec<&str> = series.iter().map(|s| s.title.as_str()).collect();
        assert!(titles.contains(&"BRZRKR"));
        assert!(!titles.contains(&"Jimmy Kimmel Live!"), "a talk show");
        assert!(!titles.contains(&"The Oscars"), "as himself");

        let page = paginate(&films, 9);
        assert_eq!((page.page, page.total_pages), (1, 1));
        assert_eq!(paginate(&[], 1).items.len(), 0);
    }

    #[test]
    fn a_collection_runs_in_release_order() {
        let c = parse_collection(COLLECTION).unwrap();
        assert_eq!(c.name, "The Matrix Collection");
        assert_eq!(c.parts[0].title, "The Matrix");
        assert!(c.parts.windows(2).all(|w| {
            w[0].release_date.is_some()
                && (w[1].release_date.is_none() || w[0].release_date <= w[1].release_date)
        }));
    }

    #[test]
    fn handles_round_trip_and_name_only_cdn_files() {
        let handle = Handle::of(Art::Backdrop, Some("/abc.jpg".into())).unwrap();
        assert_eq!(handle, "backdrop:/abc.jpg");
        let decoded = Handle::decode(&handle).unwrap();
        assert_eq!(decoded.url(true), "https://image.tmdb.org/t/p/w300/abc.jpg");
        assert_eq!(
            decoded.url(false),
            "https://image.tmdb.org/t/p/w1280/abc.jpg"
        );
        let poster = Handle::decode("poster:/p.jpg").unwrap();
        assert_eq!(poster.url(true), "https://image.tmdb.org/t/p/w342/p.jpg");
        assert_eq!(
            poster.url(false),
            "https://image.tmdb.org/t/p/original/p.jpg"
        );
        for bad in [
            "poster:https://evil.example/x.jpg",
            "poster://evil.example/x.jpg",
            "poster:/../x.jpg",
            "poster:/a/b.jpg",
            "poster:/.x",
            "poster:/",
            "poster:x.jpg",
            "banner:/x.jpg",
            "/x.jpg",
            "",
        ] {
            assert!(Handle::decode(bad).is_err(), "{bad}");
        }
        assert_eq!(Handle::of(Art::Poster, Some("http://x/y.jpg".into())), None);
        assert_eq!(Handle::of(Art::Poster, None), None);
    }
}
