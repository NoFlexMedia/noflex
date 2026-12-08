// SPDX-License-Identifier: AGPL-3.0-only
//
// Open Library's JSON API: request URLs and response parsing, pure so it is
// testable off-target against recorded fixtures.
//
// Ids are Open Library paths without the leading slash: works
// `works/OL45883W`, editions `books/OL7353617M`, authors `authors/OL23919A`
// (a credited person's id, which `image.fetch` answers with their photo).
//
// A fetch reads the edition (when the id names one), its work, and one
// search for the work by key: the search index carries the author names,
// series names and the ratings summary, which the work record alone would
// need a request each for.

use serde::Deserialize;

use crate::book::{self, Evidence, Hints};

pub const API_BASE: &str = "https://openlibrary.org";
pub const COVERS_BASE: &str = "https://covers.openlibrary.org";
/// Open Library asks clients to identify themselves; the project's contact
/// channel is GitHub, so the anonymous rate (1 request/s) applies.
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";
/// Where a cover request's redirects may lead: Open Library's covers are
/// served from the Internet Archive.
pub const COVER_HOSTS: &[&str] = &["covers.openlibrary.org", "archive.org", "*.us.archive.org"];

const SEARCH_FIELDS: &str = "key,title,subtitle,author_name,author_key,first_publish_year,edition_key,isbn,language,cover_i,number_of_pages_median,ratings_average,ratings_count,series_key,series_name,series_position,subject";
const WORK_FIELDS: &str = "key,author_key,author_name,first_publish_year,language,number_of_pages_median,ratings_average,ratings_count,series_key,series_name,series_position";
const MAX_GENRES: usize = 10;

/// Works, people and series: `works/OL…W`, `authors/OL…A`, `series/OL…L`.
pub const OPEN_LIBRARY: &str = "open-library";
/// Editions, `books/OL…M`, which name one printing or recording rather than
/// the book.
pub const OPEN_LIBRARY_EDITION: &str = "open-library-edition";
pub const ISBN: &str = "isbn";
pub const GOODREADS: &str = "goodreads";
pub const WIKIDATA: &str = "wikidata";

/// An Open Library record a plugin id names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum OlId {
    Work(String),
    Edition(String),
    Author(String),
}

impl OlId {
    /// `works/OL45883W`, `books/OL7353617M` or `authors/OL23919A`, with or
    /// without a leading slash.
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim().trim_start_matches('/');
        let (kind, key) = value.split_once('/')?;
        let digits = key.strip_prefix("OL")?;
        let (number, suffix) = digits.split_at(digits.len().checked_sub(1)?);
        if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        match (kind, suffix) {
            ("works", "W") => Some(Self::Work(key.to_string())),
            ("books", "M") => Some(Self::Edition(key.to_string())),
            ("authors", "A") => Some(Self::Author(key.to_string())),
            _ => None,
        }
    }

    /// The record `value` names in `namespace`, when the two agree: an
    /// edition only in [`OPEN_LIBRARY_EDITION`], the rest only in
    /// [`OPEN_LIBRARY`].
    pub fn from_external(namespace: &str, value: &str) -> Option<Self> {
        Self::parse(value).filter(|id| id.namespace() == namespace)
    }

    /// The `external-id` namespace the record's path goes in.
    pub fn namespace(&self) -> &'static str {
        match self {
            Self::Edition(_) => OPEN_LIBRARY_EDITION,
            Self::Work(_) | Self::Author(_) => OPEN_LIBRARY,
        }
    }

    pub fn path(&self) -> String {
        match self {
            Self::Work(key) => format!("works/{key}"),
            Self::Edition(key) => format!("books/{key}"),
            Self::Author(key) => format!("authors/{key}"),
        }
    }

    pub fn url(&self) -> String {
        format!("{API_BASE}/{}.json", self.path())
    }
}

pub fn headers() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/json".into()),
        ("user-agent".into(), USER_AGENT.into()),
    ]
}

pub fn isbn_url(isbn: &str) -> String {
    format!("{API_BASE}/isbn/{isbn}.json")
}

pub fn search_url(title: &str, authors: &[String]) -> String {
    let mut url = format!(
        "{API_BASE}/search.json?title={}",
        book::percent_encode(title.trim())
    );
    if let Some(author) = authors.first() {
        url.push_str("&author=");
        url.push_str(&book::percent_encode(author.trim()));
    }
    url.push_str("&fields=");
    url.push_str(SEARCH_FIELDS);
    url.push_str("&limit=10");
    url
}

/// The search index's entry for one work: author names, series and ratings.
pub fn work_search_url(work_key: &str) -> String {
    let query = format!("key:\"/works/{work_key}\"");
    format!(
        "{API_BASE}/search.json?q={}&fields={WORK_FIELDS}&limit=1",
        book::percent_encode(&query)
    )
}

/// A cover by Open Library cover id. `L` is the original's size (up to a
/// few hundred pixels tall), `M` a picker-sized one. Lookups by cover id,
/// unlike by ISBN, aren't held to 100 per five minutes.
pub fn cover_url(cover_id: i64, preview: bool) -> String {
    let size = if preview { "M" } else { "L" };
    format!("{COVERS_BASE}/b/id/{cover_id}-{size}.jpg?default=false")
}

pub fn author_photo_url(author_key: &str) -> String {
    format!("{COVERS_BASE}/a/olid/{author_key}-L.jpg?default=false")
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum Text {
    Plain(String),
    Typed { value: String },
}

impl Text {
    fn as_str(&self) -> &str {
        match self {
            Self::Plain(s) | Self::Typed { value: s } => s,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct KeyRef {
    key: String,
}

#[derive(Debug, Clone, Deserialize)]
struct WorkAuthor {
    author: Option<KeyRef>,
}

#[derive(Debug, Clone, Deserialize)]
struct Contributor {
    #[serde(default)]
    role: String,
    name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Identifiers {
    goodreads: Vec<String>,
    wikidata: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Edition {
    key: String,
    title: Option<String>,
    subtitle: Option<String>,
    authors: Vec<KeyRef>,
    works: Vec<KeyRef>,
    contributors: Vec<Contributor>,
    publishers: Vec<String>,
    publish_date: Option<String>,
    languages: Vec<KeyRef>,
    translated_from: Vec<KeyRef>,
    translation_of: Option<String>,
    work_titles: Vec<String>,
    number_of_pages: Option<u32>,
    edition_name: Option<String>,
    physical_format: Option<String>,
    description: Option<Text>,
    isbn_13: Vec<String>,
    isbn_10: Vec<String>,
    covers: Vec<i64>,
    identifiers: Identifiers,
}

impl Edition {
    /// The edition's work, as a key (`OL45883W`).
    pub fn work_key(&self) -> Option<String> {
        self.works
            .first()
            .and_then(|w| OlId::parse(&w.key))
            .and_then(|id| match id {
                OlId::Work(key) => Some(key),
                _ => None,
            })
    }

    pub fn key(&self) -> Option<String> {
        match OlId::parse(&self.key)? {
            OlId::Edition(key) => Some(key),
            _ => None,
        }
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Its ISBNs as ISBN-13s.
    pub fn isbns(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for raw in self.isbn_13.iter().chain(&self.isbn_10) {
            if let Some(isbn) = book::isbn13(raw)
                && !out.contains(&isbn)
            {
                out.push(isbn);
            }
        }
        out
    }

    /// A recording rather than a book: Open Library keeps audio CDs and
    /// audiobooks as editions of the book's work.
    pub fn is_audio(&self) -> bool {
        self.physical_format
            .as_deref()
            .is_some_and(|f| f.to_lowercase().contains("audio"))
    }

    pub fn covers(&self) -> Vec<i64> {
        self.covers.iter().copied().filter(|c| *c > 0).collect()
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Work {
    key: String,
    title: Option<String>,
    subtitle: Option<String>,
    authors: Vec<WorkAuthor>,
    description: Option<Text>,
    first_publish_date: Option<String>,
    subjects: Vec<String>,
    covers: Vec<i64>,
    identifiers: Identifiers,
}

impl Work {
    /// The work's key (`OL45883W`).
    pub fn key(&self) -> Option<String> {
        match OlId::parse(&self.key)? {
            OlId::Work(key) => Some(key),
            _ => None,
        }
    }

    pub fn covers(&self) -> Vec<i64> {
        self.covers.iter().copied().filter(|c| *c > 0).collect()
    }
}

/// The search index's entry for one work.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkIndex {
    author_key: Vec<String>,
    author_name: Vec<String>,
    first_publish_year: Option<i32>,
    language: Vec<String>,
    number_of_pages_median: Option<u32>,
    ratings_average: Option<f32>,
    ratings_count: Option<u64>,
    series_key: Vec<String>,
    series_name: Vec<String>,
    series_position: Vec<String>,
}

impl WorkIndex {
    fn author_name(&self, key: &str) -> Option<&str> {
        self.author_key
            .iter()
            .position(|k| k == key)
            .and_then(|i| self.author_name.get(i))
            .map(String::as_str)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SearchResponse {
    docs: Vec<SearchDoc>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SearchDoc {
    key: String,
    title: Option<String>,
    subtitle: Option<String>,
    author_name: Vec<String>,
    first_publish_year: Option<i32>,
    language: Vec<String>,
    isbn: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Author {
    name: Option<String>,
    personal_name: Option<String>,
    bio: Option<Text>,
    /// Free text, as the record's editors wrote it ("16 June 1972").
    birth_date: Option<String>,
    death_date: Option<String>,
}

impl Author {
    pub fn name(&self) -> Option<String> {
        book::non_empty(self.name.as_deref().or(self.personal_name.as_deref()))
    }

    pub fn bio(&self) -> Option<String> {
        self.bio
            .as_ref()
            .map(|bio| clean_description(bio.as_str()))
            .filter(|bio| !bio.is_empty())
    }

    /// The birth date in ISO 8601, when it reads as a date.
    pub fn born(&self) -> Option<String> {
        self.birth_date.as_deref().and_then(iso_date)
    }

    pub fn died(&self) -> Option<String> {
        self.death_date.as_deref().and_then(iso_date)
    }
}

/// An author record's free-text date as ISO 8601 `YYYY`, `YYYY-MM` or
/// `YYYY-MM-DD`: `1972`, `June 1972`, `16 June 1972`, `June 16, 1972`,
/// `1972-06-16`. Anything vaguer or wordier (`c. 1850`, `1st cent.`) is
/// `None` rather than a guess.
pub fn iso_date(text: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let month = |token: &str| {
        let token = token.trim_end_matches('.').to_ascii_lowercase();
        (token.len() >= 3)
            .then(|| MONTHS.iter().position(|m| m.starts_with(&token)))
            .flatten()
            .map(|i| i as u32 + 1)
    };
    let number = |token: &str, digits: std::ops::RangeInclusive<usize>| {
        (digits.contains(&token.len()) && token.bytes().all(|b| b.is_ascii_digit()))
            .then(|| token.parse::<u32>().ok())
            .flatten()
    };
    let year = |token: &str| number(token, 4..=4);
    let day = |token: &str| number(token, 1..=2).filter(|d| (1..=31).contains(d));
    let tokens: Vec<&str> = text.split([' ', ',']).filter(|t| !t.is_empty()).collect();
    let (y, m, d) = match tokens.as_slice() {
        [iso] => {
            let mut parts = iso.split('-');
            let y = year(parts.next()?)?;
            let m = parts.next().map(|m| number(m, 2..=2)).unwrap_or(Some(0))?;
            let d = parts.next().map(|d| number(d, 2..=2)).unwrap_or(Some(0))?;
            if parts.next().is_some() || m > 12 || d > 31 || (m == 0 && d != 0) {
                return None;
            }
            (y, m, d)
        }
        [m, y] => (year(y)?, month(m)?, 0),
        [d, m, y] if day(d).is_some() => (year(y)?, month(m)?, day(d)?),
        [m, d, y] => (year(y)?, month(m)?, day(d)?),
        _ => return None,
    };
    Some(match (m, d) {
        (0, _) => format!("{y:04}"),
        (m, 0) => format!("{y:04}-{m:02}"),
        (m, d) => format!("{y:04}-{m:02}-{d:02}"),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub id: OlId,
    pub title: String,
    pub year: Option<i32>,
    pub confidence: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub name: String,
    pub role: &'static str,
    /// An Open Library author key (`OL23919A`), for credited authors.
    pub key: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub position: Option<String>,
    /// Open Library's series key (`OL326110L`).
    pub key: Option<String>,
}

/// An id a payload carries, in its `external-id` namespace.
#[derive(Debug, Clone, PartialEq)]
pub struct Id {
    pub namespace: &'static str,
    pub value: String,
}

impl Id {
    pub fn new(namespace: &'static str, value: impl Into<String>) -> Self {
        Self {
            namespace,
            value: value.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Payload {
    pub ids: Vec<Id>,
    pub title: String,
    pub subtitle: Option<String>,
    pub original_title: Option<String>,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub original_publication_date: Option<String>,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    pub people: Vec<Person>,
    pub series: Vec<Series>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub original_language: Option<String>,
    pub edition_title: Option<String>,
    pub page_count: Option<u32>,
    /// The best cover first.
    pub covers: Vec<i64>,
    /// Open Library readers' average, out of 5, and how many.
    pub rating: Option<(f32, u64)>,
}

impl Payload {
    /// The authors' keys, so a fetch's people can be named without asking
    /// for each.
    pub fn unnamed_authors(&self) -> Vec<String> {
        self.people
            .iter()
            .filter(|p| p.name.is_empty())
            .filter_map(|p| p.key.clone())
            .collect()
    }

    /// Fills in `key`'s name, from its author record.
    pub fn name_author(&mut self, key: &str, name: String) {
        for person in &mut self.people {
            if person.key.as_deref() == Some(key) && person.name.is_empty() {
                person.name = name.clone();
            }
        }
    }

    /// Drops credits that are still unnamed.
    pub fn finish(&mut self) {
        self.people.retain(|p| !p.name.is_empty());
    }
}

pub fn parse_edition(body: &[u8]) -> Result<Edition, String> {
    let edition: Edition =
        serde_json::from_slice(body).map_err(|e| format!("edition json: {e}"))?;
    if edition.key().is_none() {
        return Err("edition without a key".into());
    }
    Ok(edition)
}

pub fn parse_work(body: &[u8]) -> Result<Work, String> {
    let work: Work = serde_json::from_slice(body).map_err(|e| format!("work json: {e}"))?;
    if !matches!(OlId::parse(&work.key), Some(OlId::Work(_))) {
        return Err("work without a key".into());
    }
    Ok(work)
}

/// The work's search index entry, or `None` when it isn't indexed yet.
pub fn parse_work_index(body: &[u8]) -> Result<Option<WorkIndex>, String> {
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        docs: Vec<WorkIndex>,
    }
    let response: Response =
        serde_json::from_slice(body).map_err(|e| format!("search json: {e}"))?;
    Ok(response.docs.into_iter().next())
}

pub fn parse_author(body: &[u8]) -> Result<Author, String> {
    serde_json::from_slice(body).map_err(|e| format!("author json: {e}"))
}

/// Title search results, scored against what the host knows.
pub fn parse_search(body: &[u8], title: &str, hints: &Hints) -> Result<Vec<Match>, String> {
    let response: SearchResponse =
        serde_json::from_slice(body).map_err(|e| format!("search json: {e}"))?;
    let mut matches: Vec<Match> = response
        .docs
        .into_iter()
        .filter_map(|doc| {
            let id = OlId::parse(&doc.key).filter(|id| matches!(id, OlId::Work(_)))?;
            let doc_title = doc.title.clone()?;
            let full = match &doc.subtitle {
                Some(sub) => format!("{doc_title}: {sub}"),
                None => doc_title.clone(),
            };
            let title_score =
                book::title_similarity(title, &doc_title).max(book::title_similarity(title, &full));
            let language_matches = hints.language.as_deref().and_then(|wanted| {
                let langs: Vec<String> = doc
                    .language
                    .iter()
                    .filter_map(|l| book::iso639_1(l))
                    .collect();
                (!langs.is_empty()).then(|| langs.iter().any(|l| l == wanted))
            });
            let mut confidence = Evidence {
                title: title_score,
                author: book::names_match(&hints.authors, &doc.author_name),
                language_matches,
                ..Evidence::default()
            }
            .confidence();
            // The scanner's ISBN is in this work, though the lookup by ISBN
            // found no edition.
            if let Some(isbn) = &hints.isbn
                && doc
                    .isbn
                    .iter()
                    .filter_map(|i| book::isbn13(i))
                    .any(|i| &i == isbn)
            {
                confidence = confidence.max(0.95);
            }
            Some(Match {
                id,
                title: doc_title,
                year: doc.first_publish_year,
                confidence,
            })
        })
        .collect();
    matches.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    Ok(matches)
}

/// The payload of a work, or of `edition` of it when the id named one.
pub fn payload(edition: Option<&Edition>, work: &Work, index: Option<&WorkIndex>) -> Payload {
    let mut out = Payload::default();
    if let Some(key) = edition.and_then(Edition::key) {
        out.ids
            .push(Id::new(OPEN_LIBRARY_EDITION, format!("books/{key}")));
    }
    if let Some(OlId::Work(key)) = OlId::parse(&work.key) {
        out.ids.push(Id::new(OPEN_LIBRARY, format!("works/{key}")));
    }
    if let Some(edition) = edition {
        out.ids
            .extend(edition.isbns().into_iter().map(|isbn| Id::new(ISBN, isbn)));
    }
    let goodreads = edition
        .map(|e| &e.identifiers.goodreads)
        .into_iter()
        .chain([&work.identifiers.goodreads])
        .flatten();
    for id in goodreads {
        push_unique(&mut out.ids, Id::new(GOODREADS, id.clone()));
    }
    // An edition's Wikidata item describes that printing, not the book.
    for id in &work.identifiers.wikidata {
        push_unique(&mut out.ids, Id::new(WIKIDATA, id.clone()));
    }

    let edition_title = edition.and_then(|e| book::non_empty(e.title.as_deref()));
    out.title = edition_title
        .or_else(|| book::non_empty(work.title.as_deref()))
        .unwrap_or_default();
    out.subtitle = match edition {
        Some(e) => book::non_empty(e.subtitle.as_deref()),
        None => book::non_empty(work.subtitle.as_deref()),
    };

    out.original_publication_date = work
        .first_publish_date
        .as_deref()
        .and_then(book::loose_date)
        .or_else(|| {
            index
                .and_then(|i| i.first_publish_year)
                .map(|y| format!("{y:04}"))
        });
    out.year = out
        .original_publication_date
        .as_deref()
        .and_then(book::year_of);
    out.release_date = match edition {
        Some(e) => e.publish_date.as_deref().and_then(book::loose_date),
        None => out.original_publication_date.clone(),
    };

    out.overview = work
        .description
        .as_ref()
        .or(edition.and_then(|e| e.description.as_ref()))
        .map(|d| clean_description(d.as_str()))
        .filter(|d| !d.is_empty());
    out.genres = genres(&work.subjects);

    // Editions often credit no authors of their own; the work's are theirs.
    let author_keys: Vec<String> = edition
        .map(|e| e.authors.iter().map(|a| a.key.clone()).collect::<Vec<_>>())
        .filter(|keys| !keys.is_empty())
        .unwrap_or_else(|| {
            work.authors
                .iter()
                .filter_map(|a| a.author.as_ref().map(|r| r.key.clone()))
                .collect()
        });
    for key in author_keys {
        let Some(OlId::Author(key)) = OlId::parse(&key) else {
            continue;
        };
        if out.people.iter().any(|p| p.key.as_deref() == Some(&key)) {
            continue;
        }
        let name = index
            .and_then(|i| i.author_name(&key))
            .map(str::to_string)
            .unwrap_or_default();
        out.people.push(Person {
            name,
            role: "Author",
            key: Some(key),
        });
    }
    if out.people.is_empty()
        && let Some(index) = index
    {
        for (key, name) in index.author_key.iter().zip(&index.author_name) {
            out.people.push(Person {
                name: name.clone(),
                role: "Author",
                key: Some(key.clone()),
            });
        }
    }
    if let Some(edition) = edition {
        for contributor in &edition.contributors {
            let (Some(name), Some(role)) = (
                book::non_empty(contributor.name.as_deref()),
                book::normalize_role(&contributor.role),
            ) else {
                continue;
            };
            let name = book::natural_name(&name);
            if !out.people.iter().any(|p| p.name == name && p.role == role) {
                out.people.push(Person {
                    name,
                    role,
                    key: None,
                });
            }
        }
    }

    if let Some(index) = index {
        for (i, name) in index.series_name.iter().enumerate() {
            out.series.push(Series {
                name: name.clone(),
                position: index
                    .series_position
                    .get(i)
                    .and_then(|p| book::series_position(p)),
                key: index.series_key.get(i).cloned(),
            });
        }
    }
    if out.series.is_empty() {
        // Older records name the series only as a subject.
        out.series = work
            .subjects
            .iter()
            .filter_map(|s| s.strip_prefix("series:"))
            .map(|name| Series {
                name: name.replace('_', " ").trim().to_string(),
                position: None,
                key: None,
            })
            .filter(|s| !s.name.is_empty())
            .collect();
    }

    if let Some(edition) = edition {
        out.publisher = edition
            .publishers
            .first()
            .and_then(|p| book::non_empty(Some(p)));
        out.language = edition.languages.first().and_then(|l| language_key(&l.key));
        out.original_language = edition
            .translated_from
            .first()
            .and_then(|l| language_key(&l.key));
        out.edition_title = book::non_empty(edition.edition_name.as_deref());
        out.page_count = edition.number_of_pages.filter(|p| *p > 0);
        if !edition.translated_from.is_empty() || edition.translation_of.is_some() {
            out.original_title = book::non_empty(edition.translation_of.as_deref())
                .or_else(|| edition.work_titles.first().cloned());
        }
    } else if let Some(index) = index {
        // A work in one language only is written in it.
        if let [only] = index.language.as_slice() {
            out.language = book::iso639_1(only);
        }
        out.page_count = index.number_of_pages_median;
    }

    out.covers = edition.map(Edition::covers).unwrap_or_default();
    for cover in work.covers() {
        if !out.covers.contains(&cover) {
            out.covers.push(cover);
        }
    }
    out.rating = index.and_then(|i| match (i.ratings_average, i.ratings_count) {
        (Some(avg), Some(count)) if count > 0 && (0.0..=5.0).contains(&avg) => Some((avg, count)),
        _ => None,
    });
    out
}

fn push_unique(ids: &mut Vec<Id>, id: Id) {
    if !ids.contains(&id) {
        ids.push(id);
    }
}

/// `/languages/eng` as ISO 639-1.
fn language_key(key: &str) -> Option<String> {
    book::iso639_1(key.rsplit('/').next()?)
}

/// A description without Open Library's trailing source notes: a rule
/// (`----------`) before "Contained in" lists, and Markdown link references.
fn clean_description(raw: &str) -> String {
    let raw = raw.replace("\r\n", "\n");
    let mut lines = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.len() >= 3 && trimmed.chars().all(|c| c == '-') {
            break;
        }
        let is_reference = trimmed.starts_with('[')
            && trimmed
                .split_once("]:")
                .is_some_and(|(label, _)| label[1..].bytes().all(|b| b.is_ascii_digit()));
        if !is_reference {
            lines.push(line.trim_end());
        }
    }
    let text = unemphasize(&unlink_markdown(&lines.join("\n")))
        .replace("\\[", "[")
        .replace("\\]", "]");
    let mut out = String::new();
    for paragraph in text.split("\n\n") {
        let paragraph = paragraph.trim();
        if !paragraph.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(paragraph);
        }
    }
    out
}

/// Markdown links (`[text](url)`) as their text: clients show the overview
/// as plain text.
fn unlink_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            let label = &after[..close];
            let target = &after[close + 2..];
            let end = target.find(')')?;
            (!label.contains(['[', '\n']) && !target[..end].contains(char::is_whitespace))
                .then_some((label, close + 2 + end + 1))
        });
        match link {
            Some((label, consumed)) => {
                out.push_str(&rest[..open]);
                out.push_str(label);
                rest = &after[consumed..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Markdown emphasis (`*title*`, `**bold**`) without its markers; a
/// bullet's `* ` stays.
fn unemphasize(text: &str) -> String {
    let text = text.replace("**", "");
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            let bullet = (*i == 0 || chars[i - 1] == '\n')
                && chars.get(i + 1).is_some_and(|next| next.is_whitespace());
            **c != '*' || bullet
        })
        .map(|(_, c)| *c)
        .collect()
}

/// Subjects that read as genres: no shelf markers ("Accessible book"),
/// prefixed tags (`nyt:…`, `series:…`) or comma-joined classification
/// strings; a BISAC path keeps its last part.
fn genres(subjects: &[String]) -> Vec<String> {
    const NOISE: &[&str] = &[
        "accessible book",
        "protected daisy",
        "in library",
        "lending library",
        "large type books",
        "open library staff picks",
        "new york times bestseller",
        "new york times reviewed",
        "long now manual for civilization",
        "internet archive wishlist",
    ];
    let mut out: Vec<String> = Vec::new();
    for subject in subjects {
        let subject = subject.trim();
        let subject = match subject.rsplit_once(" / ") {
            Some((_, last)) => last.trim(),
            None => subject,
        };
        let lower = subject.to_lowercase();
        if subject.is_empty()
            || subject.len() > 40
            || subject.contains(':')
            || subject.contains(',')
            || subject.contains('=')
            || NOISE.contains(&lower.as_str())
        {
            continue;
        }
        let mut chars = subject.chars();
        let genre: String = match chars.next() {
            Some(first) if subject.chars().all(|c| !c.is_lowercase()) => {
                // "FICTION" from a BISAC path.
                first
                    .to_uppercase()
                    .chain(chars.flat_map(char::to_lowercase))
                    .collect()
            }
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => continue,
        };
        if !out.iter().any(|g| g.eq_ignore_ascii_case(&genre)) {
            out.push(genre);
        }
        if out.len() == MAX_GENRES {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDITION: &[u8] = include_bytes!("../fixtures/edition_OL30036715M.json");
    const WORK: &[u8] = include_bytes!("../fixtures/work_OL21745884W.json");
    const WORK_INDEX: &[u8] = include_bytes!("../fixtures/work_index_OL21745884W.json");
    const SEARCH: &[u8] = include_bytes!("../fixtures/search_project_hail_mary.json");
    const TRANSLATION: &[u8] = include_bytes!("../fixtures/edition_OL61547940M.json");
    const TRANSLATED: &[u8] = include_bytes!("../fixtures/edition_OL50452317M.json");
    const TRANSLATED_WORK: &[u8] = include_bytes!("../fixtures/work_OL166894W.json");
    const SERIES_INDEX: &[u8] = include_bytes!("../fixtures/work_index_OL82563W.json");
    const AUTHOR: &[u8] = include_bytes!("../fixtures/author_OL7234434A.json");
    const AUTHOR_WITH_BIO: &[u8] = include_bytes!("../fixtures/author_OL26320A.json");

    #[test]
    fn ids_parse_and_print_as_paths() {
        assert_eq!(
            OlId::parse("works/OL21745884W"),
            Some(OlId::Work("OL21745884W".into()))
        );
        assert_eq!(
            OlId::parse("/books/OL30036715M"),
            Some(OlId::Edition("OL30036715M".into()))
        );
        assert_eq!(
            OlId::parse("authors/OL7234434A").map(|id| id.url()),
            Some("https://openlibrary.org/authors/OL7234434A.json".into())
        );
        assert_eq!(
            OlId::from_external(OPEN_LIBRARY_EDITION, "books/OL30036715M"),
            Some(OlId::Edition("OL30036715M".into()))
        );
        assert_eq!(
            OlId::from_external(OPEN_LIBRARY, "books/OL30036715M"),
            None,
            "an edition is only in its own namespace"
        );
        assert_eq!(
            OlId::from_external(OPEN_LIBRARY, "authors/OL7234434A"),
            Some(OlId::Author("OL7234434A".into()))
        );
        assert_eq!(OlId::from_external("tmdb", "works/OL21745884W"), None);
        assert_eq!(OlId::parse("works/OL123M"), None);
        assert_eq!(OlId::parse("works/OLW"), None);
        assert_eq!(OlId::parse("works/../x"), None);
    }

    #[test]
    fn urls_ask_for_what_is_parsed() {
        assert_eq!(
            search_url("Project Hail Mary", &["Andy Weir".into()]),
            format!(
                "https://openlibrary.org/search.json?title=Project%20Hail%20Mary&author=Andy%20Weir&fields={SEARCH_FIELDS}&limit=10"
            )
        );
        assert_eq!(
            work_search_url("OL82563W"),
            format!(
                "https://openlibrary.org/search.json?q=key%3A%22%2Fworks%2FOL82563W%22&fields={WORK_FIELDS}&limit=1"
            )
        );
        assert_eq!(
            cover_url(12455001, false),
            "https://covers.openlibrary.org/b/id/12455001-L.jpg?default=false"
        );
        assert_eq!(
            isbn_url("9780593135204"),
            "https://openlibrary.org/isbn/9780593135204.json"
        );
    }

    #[test]
    fn search_scores_title_and_author() {
        let hints = Hints::parse(&["author:Andy Weir".into(), "language:en".into()]);
        let matches = parse_search(SEARCH, "Project Hail Mary", &hints).unwrap();
        assert_eq!(matches[0].id, OlId::Work("OL21745884W".into()));
        assert_eq!(matches[0].year, Some(2021));
        assert!(matches[0].confidence > 0.95, "{}", matches[0].confidence);

        let wrong_author = Hints::parse(&["author:Brandon Sanderson".into()]);
        let matches = parse_search(SEARCH, "Project Hail Mary", &wrong_author).unwrap();
        assert!(matches[0].confidence <= book::UNCONFIRMED_CAP);
        assert!(parse_search(b"<html>", "x", &hints).is_err());
    }

    #[test]
    fn an_edition_payload_merges_its_work_and_index_entry() {
        let edition = parse_edition(EDITION).unwrap();
        let work = parse_work(WORK).unwrap();
        let index = parse_work_index(WORK_INDEX).unwrap();
        assert_eq!(edition.work_key().as_deref(), Some("OL21745884W"));
        let p = payload(Some(&edition), &work, index.as_ref());
        assert_eq!(
            p.ids[..3],
            [
                Id::new(OPEN_LIBRARY_EDITION, "books/OL30036715M"),
                Id::new(OPEN_LIBRARY, "works/OL21745884W"),
                Id::new(ISBN, "9780593135204"),
            ]
        );
        assert!(p.ids.contains(&Id::new(GOODREADS, "79106958")));
        assert!(p.ids.contains(&Id::new(WIKIDATA, "Q106852836")));
        assert!(
            !p.ids.contains(&Id::new(WIKIDATA, "Q107545582")),
            "the edition's item"
        );
        assert_eq!(p.title, "Project Hail Mary");
        assert_eq!(p.release_date.as_deref(), Some("2021-05-04"));
        assert_eq!(p.year, Some(2021));
        assert_eq!(p.publisher.as_deref(), Some("Ballantine Books"));
        assert_eq!(p.language.as_deref(), Some("en"));
        assert_eq!(p.page_count, Some(496));
        assert_eq!(
            p.people,
            [Person {
                name: "Andy Weir".into(),
                role: "Author",
                key: Some("OL7234434A".into()),
            }]
        );
        assert_eq!(p.covers[0], 12455001, "the edition's own cover first");
        assert!(p.covers.contains(&11200092));
        let overview = p.overview.unwrap();
        assert!(overview.starts_with("Ryland Grace is the sole survivor"));
        assert!(overview.contains("\n\nHis crewmates dead"));
        assert!(overview.contains("rival The Martian"), "emphasis unmarked");
        assert!(p.genres.contains(&"Hard science-fiction".to_string()));
        assert!(p.genres.contains(&"Science Fiction".to_string()) || p.genres.len() == 10);
        assert!(
            !p.genres
                .iter()
                .any(|g| g.contains("nyt") || g == "New York Times bestseller")
        );
        assert!(p.genres.len() <= MAX_GENRES);
        let (avg, count) = p.rating.unwrap();
        assert!((avg - 4.5366).abs() < 0.01 && count == 205);
    }

    #[test]
    fn a_translation_names_its_original_and_translator() {
        let work = parse_work(TRANSLATED_WORK).unwrap();
        let german = parse_edition(TRANSLATION).unwrap();
        let p = payload(Some(&german), &work, None);
        assert_eq!(p.title, "Schuld und Sühne");
        assert_eq!(p.subtitle.as_deref(), Some("Roman"));
        assert_eq!(
            p.original_title.as_deref(),
            Some("Преступление и наказание")
        );
        assert_eq!(p.language.as_deref(), Some("de"));
        assert_eq!(p.original_language.as_deref(), Some("ru"));
        assert_eq!(p.edition_title.as_deref(), Some("5. Auflage"));
        assert_eq!(p.release_date.as_deref(), Some("1991-12"));
        assert_eq!(p.ids.iter().filter(|i| i.namespace == ISBN).count(), 1);
        assert!(
            p.ids.contains(&Id::new(ISBN, "9783442075317")),
            "ISBN-10 converted"
        );
        // The edition credits no authors; the work's are its own, still to be
        // named from their records.
        assert_eq!(p.unnamed_authors(), ["OL22242A"]);

        let english = parse_edition(TRANSLATED).unwrap();
        let mut p = payload(Some(&english), &work, None);
        assert_eq!(
            p.original_title.as_deref(),
            Some("Prestuplenie i nakazanie")
        );
        p.name_author("OL22242A", "Fyodor Dostoevsky".into());
        p.finish();
        assert_eq!(
            p.people
                .iter()
                .map(|x| (x.name.as_str(), x.role))
                .collect::<Vec<_>>(),
            [
                ("Fyodor Dostoevsky", "Author"),
                ("Sidney Monas", "Translator")
            ],
            "the afterword's credit isn't a role the host shows"
        );
        let overview = p.overview.unwrap();
        assert!(overview.starts_with("From wikipedia:\n\nCrime and Punishment (Russian:"));
        assert!(!overview.contains("See also"));
        assert!(!overview.contains("](http"));
    }

    #[test]
    fn a_work_payload_takes_series_from_the_index() {
        let work = Work {
            key: "/works/OL82563W".into(),
            title: Some("Harry Potter and the Philosopher's Stone".into()),
            ..Work::default()
        };
        let index = parse_work_index(SERIES_INDEX).unwrap();
        let p = payload(None, &work, index.as_ref());
        assert_eq!(p.ids, [Id::new(OPEN_LIBRARY, "works/OL82563W")]);
        assert_eq!(
            p.series,
            [Series {
                name: "Harry Potter".into(),
                position: Some("1".into()),
                key: Some("OL326110L".into()),
            }]
        );
        assert_eq!(p.people[0].name, "J. K. Rowling");
    }

    #[test]
    fn subjects_name_a_series_when_the_index_has_none() {
        let work = Work {
            key: "/works/OL15358691W".into(),
            title: Some("The Way of Kings".into()),
            subjects: vec!["Fantasy".into(), "series:Stormlight Archive".into()],
            ..Work::default()
        };
        let p = payload(None, &work, None);
        assert_eq!(p.series[0].name, "Stormlight Archive");
        assert_eq!(p.genres, ["Fantasy"]);
    }

    #[test]
    fn descriptions_lose_source_notes() {
        assert_eq!(
            unemphasize("*Dune* is **big**\n* a bullet"),
            "Dune is big\n* a bullet"
        );
        let raw = "A story.\r\n\r\nMore story ([source][1])\r\n\r\n[1]: https://example.com\r\n\r\n----------\r\n**Contained in:**\r\nOmnibus";
        assert_eq!(
            clean_description(raw),
            "A story.\n\nMore story ([source][1])"
        );
    }

    #[test]
    fn audio_editions_are_told_apart() {
        let audio: Edition = serde_json::from_str(
            r#"{"key":"/books/OL1M","physical_format":"Audio CD","works":[{"key":"/works/OL2W"}]}"#,
        )
        .unwrap();
        assert!(audio.is_audio());
        assert!(!parse_edition(EDITION).unwrap().is_audio());
    }

    #[test]
    fn author_records_name_people() {
        let weir = parse_author(AUTHOR).unwrap();
        assert_eq!(weir.name().as_deref(), Some("Andy Weir"));
        assert_eq!(weir.born().as_deref(), Some("1972-06-16"));
        assert_eq!((weir.bio(), weir.died()), (None, None));

        let tolkien = parse_author(AUTHOR_WITH_BIO).unwrap();
        assert_eq!(tolkien.born().as_deref(), Some("1892-01-03"));
        assert_eq!(tolkien.died().as_deref(), Some("1973-09-02"));
        let bio = tolkien.bio().unwrap();
        assert!(bio.starts_with("John Ronald Reuel Tolkien"));
        assert!(bio.contains("author of The Hobbit"), "{bio}");
        assert!(!bio.contains("[1]:"), "{bio}");
    }

    #[test]
    fn free_text_dates_read_as_iso_or_not_at_all() {
        for (text, iso) in [
            ("1972", Some("1972")),
            ("June 1972", Some("1972-06")),
            ("16 June 1972", Some("1972-06-16")),
            ("June 16, 1972", Some("1972-06-16")),
            ("16 Jun. 1972", Some("1972-06-16")),
            ("1972-06-16", Some("1972-06-16")),
            ("1972-06", Some("1972-06")),
            ("c. 1850", None),
            ("1st cent.", None),
            ("1972-13-01", None),
            ("32 June 1972", None),
            ("", None),
        ] {
            assert_eq!(iso_date(text).as_deref(), iso, "{text:?}");
        }
    }
}
