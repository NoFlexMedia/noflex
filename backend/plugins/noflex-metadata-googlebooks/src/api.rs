// SPDX-License-Identifier: AGPL-3.0-only
//
// The Google Books API: request URLs and response parsing, pure so it is
// testable off-target against fixtures.
//
// A volume is one edition (a printing, an ebook) and its id names only it.
// A lookup by ISBN lists volumes in the search's short form; the volume's
// own record carries the larger cover links and its series, whose name
// takes one more request.

use serde::Deserialize;

use crate::book::{self, Evidence, Hints};

pub const API_BASE: &str = "https://www.googleapis.com/books/v1";
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";
/// Where covers are served from; `books/content` may redirect to the
/// user-content host.
pub const COVER_HOSTS: &[&str] = &["books.google.com", "books.googleusercontent.com"];

pub const GOOGLEBOOKS: &str = "googlebooks";
pub const GOOGLEBOOKS_SERIES: &str = "googlebooks-series";
pub const ISBN: &str = "isbn";

const MAX_GENRES: usize = 10;
/// Google's quota windows: a per-minute one resets quickly, the daily one
/// at midnight Pacific; an hour keeps a scan from spending calls on it.
const MINUTE_BACKOFF_SECS: u32 = 60;
const DAILY_BACKOFF_SECS: u32 = 3600;

/// What an id asks Google Books for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Lookup {
    Isbn(String),
    Volume(String),
}

impl Lookup {
    /// The lookup an external id names; `None` for one Google Books can't
    /// answer, which the plugin answers `not-found` without a request.
    pub fn from_external(namespace: &str, value: &str) -> Option<Self> {
        match namespace {
            ISBN => book::isbn13(value).map(Self::Isbn),
            GOOGLEBOOKS => volume_id(value).map(Self::Volume),
            _ => None,
        }
    }
}

/// A volume id as Google writes them: URL-safe base64 characters.
pub fn volume_id(raw: &str) -> Option<String> {
    let id = raw.trim();
    (!id.is_empty()
        && id.len() <= 32
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    .then(|| id.to_string())
}

/// Why the plugin asks nothing: NoFlex has no shared key, and Google's
/// anonymous quota, shared by every keyless caller, runs out.
pub const NO_KEY: &str = "no API key is set; add one with the Books API enabled from console.cloud.google.com in the plugin's settings";

/// An API request's headers, or `None` without a key, when nothing is
/// asked. The key goes in a header rather than the URL, which the host's
/// audit log records.
pub fn api_headers(key: Option<&str>) -> Option<Vec<(String, String)>> {
    let key = key.map(str::trim).filter(|k| !k.is_empty())?;
    let mut headers = cover_headers();
    headers.push(("x-goog-api-key".into(), key.into()));
    Some(headers)
}

/// A cover download's headers: the cover service takes no key.
pub fn cover_headers() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/json".into()),
        ("user-agent".into(), USER_AGENT.into()),
    ]
}

pub fn isbn_url(isbn: &str) -> String {
    format!("{API_BASE}/volumes?q=isbn:{isbn}&maxResults=10&printType=books")
}

pub fn volume_url(id: &str) -> String {
    format!("{API_BASE}/volumes/{}", book::percent_encode(id))
}

pub fn series_url(id: &str) -> String {
    format!(
        "{API_BASE}/series/get?series_id={}",
        book::percent_encode(id)
    )
}

pub fn search_url(title: &str, authors: &[String]) -> String {
    let quoted = |s: &str| s.replace('"', " ").trim().to_string();
    let mut query = format!("intitle:\"{}\"", quoted(title));
    if let Some(author) = authors.first() {
        query.push_str(&format!(" inauthor:\"{}\"", quoted(author)));
    }
    format!(
        "{API_BASE}/volumes?q={}&maxResults=10&printType=books",
        book::percent_encode(&query)
    )
}

/// The cover of volume `id` straight from its cover service, which needs
/// no API request: `zoom=0` is the largest it has, `zoom=2` about 300
/// pixels across.
pub fn cover_url(id: &str, preview: bool) -> String {
    format!(
        "https://books.google.com/books/content?id={}&printsec=frontcover&img=1&zoom={}&source=gbs_api",
        book::percent_encode(id),
        if preview { 2 } else { 0 }
    )
}

/// A cover link as the API gives it, over https and without the page-curl
/// effect it draws on thumbnails.
pub fn clean_cover_link(link: &str) -> Option<String> {
    let link = link.trim();
    let link = match link.strip_prefix("http://") {
        Some(rest) => format!("https://{rest}"),
        None => link.to_string(),
    };
    if !link.starts_with("https://") {
        return None;
    }
    Some(link.replace("&edge=curl", ""))
}

/// Whether an answer from the cover service is its "image not available"
/// placeholder: covers come back as JPEG, the placeholder as a PNG.
pub fn is_placeholder(url: &str, mime: &str) -> bool {
    url.contains("/books/content?") && mime == "image/png"
}

/// How long Google refuses when a refusal is for its quota (`Some(secs)`),
/// `None` for anything else.
pub fn rate_limit(status: u16, body: &[u8]) -> Option<u32> {
    #[derive(Deserialize)]
    struct Reason {
        #[serde(default)]
        reason: String,
    }
    #[derive(Deserialize)]
    struct Error {
        #[serde(default)]
        message: String,
        #[serde(default)]
        errors: Vec<Reason>,
    }
    #[derive(Deserialize)]
    struct Response {
        error: Error,
    }
    let error = serde_json::from_slice::<Response>(body)
        .ok()
        .map(|r| r.error);
    let reasons: Vec<&str> = error
        .iter()
        .flat_map(|e| e.errors.iter().map(|r| r.reason.as_str()))
        .collect();
    let quota = status == 429
        || reasons.iter().any(|r| {
            matches!(
                *r,
                "rateLimitExceeded"
                    | "userRateLimitExceeded"
                    | "dailyLimitExceeded"
                    | "quotaExceeded"
            )
        });
    if !quota {
        return None;
    }
    let daily = reasons.contains(&"dailyLimitExceeded")
        || error
            .as_ref()
            .is_some_and(|e| e.message.to_lowercase().contains("per day"));
    Some(if daily {
        DAILY_BACKOFF_SECS
    } else {
        MINUTE_BACKOFF_SECS
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Identifier {
    #[serde(rename = "type")]
    kind: String,
    identifier: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ImageLinks {
    small_thumbnail: Option<String>,
    thumbnail: Option<String>,
    small: Option<String>,
    medium: Option<String>,
    large: Option<String>,
    extra_large: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct VolumeSeries {
    series_id: String,
    order_number: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SeriesInfo {
    book_display_number: Option<String>,
    volume_series: Vec<VolumeSeries>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct VolumeInfo {
    title: Option<String>,
    subtitle: Option<String>,
    authors: Vec<String>,
    publisher: Option<String>,
    published_date: Option<String>,
    description: Option<String>,
    industry_identifiers: Vec<Identifier>,
    page_count: Option<u32>,
    printed_page_count: Option<u32>,
    print_type: Option<String>,
    categories: Vec<String>,
    average_rating: Option<f32>,
    ratings_count: Option<u64>,
    language: Option<String>,
    image_links: Option<ImageLinks>,
    series_info: Option<SeriesInfo>,
}

/// One volume, from a listing or its own record.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Volume {
    pub id: String,
    volume_info: VolumeInfo,
}

impl Volume {
    pub fn title(&self) -> Option<&str> {
        self.volume_info
            .title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
    }

    /// Its ISBNs, as ISBN-13s, its own ISBN-13 first.
    pub fn isbns(&self) -> Vec<String> {
        let mut ids: Vec<&Identifier> = self.volume_info.industry_identifiers.iter().collect();
        ids.sort_by_key(|i| i.kind != "ISBN_13");
        let mut out: Vec<String> = Vec::new();
        for id in ids {
            if let Some(isbn) = book::isbn13(&id.identifier)
                && !out.contains(&isbn)
            {
                out.push(isbn);
            }
        }
        out
    }

    pub fn carries(&self, isbn: &str) -> bool {
        self.isbns().iter().any(|i| i == isbn)
    }

    /// A book, not a magazine.
    fn is_book(&self) -> bool {
        self.volume_info
            .print_type
            .as_deref()
            .is_none_or(|t| t.eq_ignore_ascii_case("BOOK"))
    }

    /// Its largest cover link, cleaned up. A thumbnail is the cover
    /// service's, which serves its largest at `zoom=0`.
    pub fn cover(&self) -> Option<String> {
        let links = self.volume_info.image_links.as_ref()?;
        if let Some(link) = [
            &links.extra_large,
            &links.large,
            &links.medium,
            &links.small,
        ]
        .into_iter()
        .flatten()
        .next()
        {
            return clean_cover_link(link);
        }
        links
            .thumbnail
            .as_ref()
            .or(links.small_thumbnail.as_ref())
            .map(|_| cover_url(&self.id, false))
    }

    /// The series its record names, by Google's id, with its place.
    pub fn series(&self) -> Option<(String, Option<String>)> {
        let info = self.volume_info.series_info.as_ref()?;
        let series = info.volume_series.first()?;
        let id = volume_id(&series.series_id)?;
        let position = info
            .book_display_number
            .as_deref()
            .and_then(book::series_position)
            .or_else(|| series.order_number.and_then(book::position_from_f64));
        Some((id, position))
    }

    /// How well this volume answers a search for `title` with `hints`.
    pub fn evidence(&self, title: &str, hints: &Hints) -> Evidence {
        let own = self.title().unwrap_or_default();
        let full = match &self.volume_info.subtitle {
            Some(sub) => format!("{own}: {sub}"),
            None => own.to_string(),
        };
        let language_matches = hints
            .language
            .as_deref()
            .zip(
                self.volume_info
                    .language
                    .as_deref()
                    .and_then(book::iso639_1),
            )
            .map(|(wanted, own)| wanted == own);
        Evidence {
            title: book::title_similarity(title, own).max(book::title_similarity(title, &full)),
            author: book::names_match(&hints.authors, &self.volume_info.authors),
            language_matches,
            ..Evidence::default()
        }
    }

    pub fn year(&self) -> Option<i32> {
        self.volume_info
            .published_date
            .as_deref()
            .and_then(book::loose_date)
            .as_deref()
            .and_then(book::year_of)
    }
}

/// A listing's volumes: books only, each with a title.
pub fn parse_volumes(body: &[u8]) -> Result<Vec<Volume>, String> {
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        items: Vec<Volume>,
    }
    let response: Response =
        serde_json::from_slice(body).map_err(|e| format!("volumes json: {e}"))?;
    Ok(response
        .items
        .into_iter()
        .filter(|v| v.is_book() && v.title().is_some() && volume_id(&v.id).is_some())
        .collect())
}

pub fn parse_volume(body: &[u8]) -> Result<Volume, String> {
    let volume: Volume = serde_json::from_slice(body).map_err(|e| format!("volume json: {e}"))?;
    if volume.title().is_none() || volume_id(&volume.id).is_none() {
        return Err("google books volume without a title or id".into());
    }
    Ok(volume)
}

/// The volume of `volumes` that carries `isbn`: Google's search matches
/// loosely, and an answer for another printing would pair the wrong books.
pub fn volume_for_isbn(volumes: Vec<Volume>, isbn: &str) -> Option<Volume> {
    volumes.into_iter().find(|v| v.carries(isbn))
}

/// The name of series `id`, from a `series/get` answer.
pub fn parse_series_title(body: &[u8], id: &str) -> Result<Option<String>, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Series {
        #[serde(default)]
        series_id: String,
        title: Option<String>,
    }
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        series: Vec<Series>,
    }
    let response: Response =
        serde_json::from_slice(body).map_err(|e| format!("series json: {e}"))?;
    Ok(response
        .series
        .into_iter()
        .find(|s| s.series_id == id)
        .and_then(|s| book::non_empty(s.title.as_deref())))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub id: String,
    pub title: String,
    pub year: Option<i32>,
    pub confidence: f32,
}

/// A search's candidates, best first.
pub fn matches(volumes: &[Volume], title: &str, hints: &Hints) -> Vec<Match> {
    let mut out: Vec<Match> = volumes
        .iter()
        .map(|volume| {
            let mut confidence = volume.evidence(title, hints).confidence();
            if hints
                .isbn
                .as_deref()
                .is_some_and(|isbn| volume.carries(isbn))
            {
                confidence = confidence.max(0.95);
            }
            Match {
                id: volume.id.clone(),
                title: volume.title().unwrap_or_default().to_string(),
                year: volume.year(),
                confidence,
            }
        })
        .collect();
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub position: Option<String>,
    pub id: String,
}

/// What a fetch answers, before the WIT glue.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Payload {
    /// `(namespace, value)`.
    pub ids: Vec<(&'static str, String)>,
    pub title: String,
    pub subtitle: Option<String>,
    pub authors: Vec<String>,
    /// The volume's, which is this edition's, not the book's first.
    pub release_date: Option<String>,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub page_count: Option<u32>,
    /// Readers' average out of 5, and how many.
    pub rating: Option<(f32, u64)>,
    pub series: Vec<Series>,
    pub cover: Option<String>,
}

/// The payload of `volume`. `asked_isbn` is the ISBN the lookup was by;
/// otherwise the volume's own ISBN-13 names the edition. Never any other:
/// the host pairs a book's formats by ISBN. `series_name` is the name of
/// the series its record names, when that could be read.
pub fn payload(volume: &Volume, asked_isbn: Option<&str>, series_name: Option<String>) -> Payload {
    let info = &volume.volume_info;
    let mut ids = vec![(GOOGLEBOOKS, volume.id.clone())];
    if let Some(isbn) = asked_isbn
        .map(str::to_string)
        .or_else(|| volume.isbns().into_iter().next())
    {
        ids.push((ISBN, isbn));
    }
    let mut genres: Vec<String> = Vec::new();
    // "Fiction / Fantasy / Epic": each level is a genre of its own.
    for category in &info.categories {
        for part in category.split('/') {
            let part = part.trim();
            if !part.is_empty()
                && !part.eq_ignore_ascii_case("general")
                && !genres.iter().any(|g| g.eq_ignore_ascii_case(part))
            {
                genres.push(part.to_string());
            }
        }
    }
    genres.truncate(MAX_GENRES);
    let series = volume
        .series()
        .zip(series_name)
        .map(|((id, position), name)| Series { name, position, id })
        .into_iter()
        .collect();
    Payload {
        ids,
        title: volume.title().unwrap_or_default().to_string(),
        subtitle: book::non_empty(info.subtitle.as_deref()),
        authors: info
            .authors
            .iter()
            .filter_map(|a| book::non_empty(Some(a)))
            .collect(),
        release_date: info.published_date.as_deref().and_then(book::loose_date),
        overview: info
            .description
            .as_deref()
            .map(book::strip_html)
            .filter(|s| !s.is_empty()),
        genres,
        publisher: book::non_empty(info.publisher.as_deref()),
        language: info.language.as_deref().and_then(book::iso639_1),
        page_count: info
            .page_count
            .filter(|n| *n > 0)
            .or(info.printed_page_count.filter(|n| *n > 0)),
        rating: match (info.average_rating, info.ratings_count) {
            (Some(avg), Some(n)) if n > 0 && (0.0..=5.0).contains(&avg) => Some((avg, n)),
            _ => None,
        },
        series,
        cover: volume.cover(),
    }
}

#[cfg(test)]
mod tests {
    // The volume fixtures are hand-written in the API's documented shape;
    // `error_daily_quota.json` is a recorded answer.
    use super::*;

    const BY_ISBN: &[u8] = include_bytes!("../fixtures/isbn_9780765326355.json");
    const VOLUME: &[u8] = include_bytes!("../fixtures/volume_-fH-u9sGtIkC.json");
    const SERIES: &[u8] = include_bytes!("../fixtures/series_4VX5GwAAABDp3M.json");
    const SEARCH: &[u8] = include_bytes!("../fixtures/search_dune.json");
    const QUOTA: &[u8] = include_bytes!("../fixtures/error_daily_quota.json");

    #[test]
    fn ids_name_lookups_and_others_need_no_request() {
        assert_eq!(
            Lookup::from_external("isbn", "0-7653-2635-3"),
            Some(Lookup::Isbn("9780765326355".into()))
        );
        assert_eq!(
            Lookup::from_external(GOOGLEBOOKS, "-fH-u9sGtIkC"),
            Some(Lookup::Volume("-fH-u9sGtIkC".into()))
        );
        assert_eq!(Lookup::from_external(GOOGLEBOOKS, "a/../b"), None);
        assert_eq!(Lookup::from_external("open-library", "works/OL1W"), None);
        assert_eq!(Lookup::from_external("asin", "B003ZWFO7E"), None);
    }

    #[test]
    fn urls_keep_the_key_out() {
        assert_eq!(
            isbn_url("9780765326355"),
            "https://www.googleapis.com/books/v1/volumes?q=isbn:9780765326355&maxResults=10&printType=books"
        );
        assert_eq!(
            search_url("Dune", &["Frank Herbert".into()]),
            "https://www.googleapis.com/books/v1/volumes?q=intitle%3A%22Dune%22%20inauthor%3A%22Frank%20Herbert%22&maxResults=10&printType=books"
        );
        assert_eq!(
            series_url("4VX5GwAAABDp3M"),
            "https://www.googleapis.com/books/v1/series/get?series_id=4VX5GwAAABDp3M"
        );
        assert!(
            api_headers(Some(" k "))
                .unwrap()
                .iter()
                .any(|(n, v)| n == "x-goog-api-key" && v == "k")
        );
        assert!(cover_headers().iter().all(|(n, _)| n != "x-goog-api-key"));
    }

    #[test]
    fn no_key_means_no_request() {
        assert_eq!(api_headers(None), None);
        assert_eq!(api_headers(Some("  ")), None);
    }

    #[test]
    fn an_isbn_lookup_takes_only_the_volume_that_carries_it() {
        let volumes = parse_volumes(BY_ISBN).unwrap();
        assert_eq!(volumes.len(), 2);
        let found = volume_for_isbn(volumes.clone(), "9780765326355").unwrap();
        assert_eq!(found.id, "-fH-u9sGtIkC");
        assert_eq!(
            volume_for_isbn(volumes, "9780441172719").map(|v| v.id),
            None
        );
    }

    #[test]
    fn a_volume_payload_carries_series_categories_and_the_largest_cover() {
        let volume = parse_volume(VOLUME).unwrap();
        let (series_id, position) = volume.series().unwrap();
        assert_eq!(series_id, "4VX5GwAAABDp3M");
        assert_eq!(position.as_deref(), Some("1"));
        let name = parse_series_title(SERIES, &series_id).unwrap();
        assert_eq!(name.as_deref(), Some("The Stormlight Archive"));

        let p = payload(&volume, Some("9780765326355"), name);
        assert_eq!(
            p.ids,
            [
                (GOOGLEBOOKS, "-fH-u9sGtIkC".to_string()),
                (ISBN, "9780765326355".to_string()),
            ]
        );
        assert_eq!(p.title, "The Way of Kings");
        assert_eq!(
            p.subtitle.as_deref(),
            Some("Book One of the Stormlight Archive")
        );
        assert_eq!(p.authors, ["Brandon Sanderson"]);
        assert_eq!(p.release_date.as_deref(), Some("2010-08-31"));
        assert_eq!(
            p.genres,
            ["Fiction", "Fantasy", "Epic", "Action & Adventure"]
        );
        assert_eq!(p.page_count, Some(1007));
        assert_eq!(p.language.as_deref(), Some("en"));
        assert_eq!(p.publisher.as_deref(), Some("Tor"));
        assert_eq!(p.rating, Some((4.5, 312)));
        let overview = p.overview.unwrap();
        assert!(!overview.contains('<'), "{overview}");
        assert!(overview.starts_with("Introduces Roshar"));
        assert_eq!(
            p.series,
            [Series {
                name: "The Stormlight Archive".into(),
                position: Some("1".into()),
                id: "4VX5GwAAABDp3M".into(),
            }]
        );
        assert_eq!(
            p.cover.as_deref(),
            Some(
                "https://books.google.com/books/publisher/content?id=-fH-u9sGtIkC&printsec=frontcover&img=1&zoom=6&imgtk=AFLRE73&source=gbs_api"
            )
        );

        // Fetched by volume, the volume's own ISBN-13 names the edition.
        let by_id = payload(&volume, None, None);
        assert_eq!(by_id.ids[1], (ISBN, "9780765326355".to_string()));
        assert!(by_id.series.is_empty(), "no series without its name");
    }

    #[test]
    fn a_listings_thumbnail_becomes_the_largest_cover() {
        let volumes = parse_volumes(BY_ISBN).unwrap();
        assert_eq!(
            volumes[1].cover().as_deref(),
            Some(
                "https://books.google.com/books/content?id=-fH-u9sGtIkC&printsec=frontcover&img=1&zoom=0&source=gbs_api"
            )
        );
        assert!(is_placeholder(&cover_url("x", false), "image/png"));
        assert!(!is_placeholder(&cover_url("x", false), "image/jpeg"));
        assert!(cover_url("x", true).contains("zoom=2"));
    }

    #[test]
    fn search_ranks_the_book_over_its_namesakes_and_drops_magazines() {
        let volumes = parse_volumes(SEARCH).unwrap();
        assert_eq!(volumes.len(), 2, "the magazine is dropped");
        let hints = Hints::parse(&["author:Frank Herbert".into()]);
        let found = matches(&volumes, "Dune", &hints);
        assert_eq!(found[0].id, "B1hSG45JCX4C");
        assert!(found[0].confidence >= 0.85, "{}", found[0].confidence);
        assert!(found[1].confidence < 0.6, "{}", found[1].confidence);

        let by_isbn = Hints::parse(&["isbn:9780441172719".into()]);
        assert!(matches(&volumes, "Dune", &by_isbn)[0].confidence >= 0.95);
    }

    #[test]
    fn quota_refusals_wait_and_others_dont() {
        assert_eq!(rate_limit(429, QUOTA), Some(DAILY_BACKOFF_SECS));
        let minute = br#"{"error":{"code":403,"message":"Rate Limit Exceeded","errors":[{"reason":"userRateLimitExceeded"}]}}"#;
        assert_eq!(rate_limit(403, minute), Some(MINUTE_BACKOFF_SECS));
        let bad_key = br#"{"error":{"code":400,"message":"API key not valid.","errors":[{"reason":"badRequest"}]}}"#;
        assert_eq!(rate_limit(400, bad_key), None);
        assert_eq!(rate_limit(403, b"<html>"), None);
        assert!(parse_volume(br#"{"id":"x"}"#).is_err());
        assert!(parse_volumes(b"{").is_err());
    }
}
