// SPDX-License-Identifier: AGPL-3.0-only
//
// The iTunes Search API's audiobooks: request URLs and response parsing,
// pure so it is testable off-target against recorded fixtures.
//
// A recording's id is its iTunes collection id. The API names no narrator
// and no runtime, so it can't tell one recording of a book from another;
// its matches stay below an exact title and author's.

use serde::Deserialize;

use crate::book::{self, Evidence, Hints};

pub const API_BASE: &str = "https://itunes.apple.com";
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";
/// Apple's artwork CDN.
pub const IMAGE_HOSTS: &[&str] = &["*.mzstatic.com"];
/// The most a match scores unless its title and author are exactly the
/// wanted ones: without a narrator or runtime, it may be another recording.
pub const UNVERIFIED_CAP: f32 = 0.7;

pub fn headers() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/json".into()),
        ("user-agent".into(), USER_AGENT.into()),
    ]
}

/// An ISO 3166-1 alpha-2 storefront, lowercase; the US store's for anything
/// else.
pub fn country(raw: &str) -> String {
    let code = raw.trim().to_ascii_lowercase();
    if code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase()) {
        code
    } else {
        "us".into()
    }
}

pub fn search_url(country: &str, title: &str, author: Option<&str>) -> String {
    let term = match author {
        Some(author) => format!("{} {}", title.trim(), author.trim()),
        None => title.trim().to_string(),
    };
    format!(
        "{API_BASE}/search?term={}&media=audiobook&entity=audiobook&country={country}&limit=10",
        book::percent_encode(&term)
    )
}

pub fn lookup_url(country: &str, id: u64) -> String {
    format!("{API_BASE}/lookup?id={id}&entity=audiobook&country={country}")
}

/// An iTunes collection id.
pub fn collection_id(raw: &str) -> Option<u64> {
    raw.trim().parse().ok().filter(|id| *id > 0)
}

/// Artwork at `size` pixels square: Apple's image URLs carry their size,
/// and the CDN scales the original (to at most its own size, ~2400).
pub fn artwork_url(url_100: &str, size: u32) -> String {
    url_100.replace("100x100bb", &format!("{size}x{size}bb"))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Audiobook {
    wrapper_type: String,
    collection_id: u64,
    collection_name: String,
    artist_name: Option<String>,
    artwork_url100: Option<String>,
    copyright: Option<String>,
    release_date: Option<String>,
    primary_genre_name: Option<String>,
    description: Option<String>,
}

impl Audiobook {
    pub fn id(&self) -> u64 {
        self.collection_id
    }

    /// Its title without the "(Unabridged)" Apple appends, and what that
    /// said.
    pub fn title(&self) -> (String, Option<bool>) {
        let name = self.collection_name.trim();
        for (suffix, abridged) in [("(Unabridged)", false), ("(Abridged)", true)] {
            if let Some(stem) = name.strip_suffix(suffix) {
                return (stem.trim().to_string(), Some(abridged));
            }
        }
        (name.to_string(), None)
    }

    /// The credited authors: Apple joins several into one name.
    pub fn authors(&self) -> Vec<String> {
        let Some(artist) = self.artist_name.as_deref() else {
            return Vec::new();
        };
        artist
            .split(" & ")
            .flat_map(|part| part.split(", "))
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect()
    }

    pub fn year(&self) -> Option<i32> {
        self.release_date
            .as_deref()
            .and_then(book::loose_date)
            .as_deref()
            .and_then(book::year_of)
    }

    pub fn artwork(&self) -> Option<String> {
        self.artwork_url100
            .as_deref()
            .filter(|url| url.contains("100x100bb"))
            .map(|url| artwork_url(url, 3000))
    }

    /// How well this answers a search for `title` with `hints`.
    pub fn confidence(&self, title: &str, hints: &Hints) -> f32 {
        let (own, _) = self.title();
        let evidence = Evidence {
            title: book::title_similarity(title, &own),
            author: book::names_match(&hints.authors, &self.authors()),
            ..Evidence::default()
        };
        let confidence = evidence.confidence();
        let exact = evidence.title >= 1.0 && evidence.author.is_some_and(|a| a >= 0.95);
        if exact {
            confidence
        } else {
            confidence.min(UNVERIFIED_CAP)
        }
    }
}

/// The audiobooks of a search or lookup answer.
pub fn parse(body: &[u8]) -> Result<Vec<Audiobook>, String> {
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        results: Vec<Audiobook>,
    }
    let response: Response =
        serde_json::from_slice(body).map_err(|e| format!("itunes json: {e}"))?;
    Ok(response
        .results
        .into_iter()
        .filter(|r| {
            r.wrapper_type == "audiobook"
                && r.collection_id > 0
                && !r.collection_name.trim().is_empty()
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Payload {
    pub id: u64,
    pub title: String,
    pub abridged: Option<bool>,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    pub authors: Vec<String>,
    pub publisher: Option<String>,
    pub artwork: Option<String>,
}

pub fn payload(book: &Audiobook) -> Payload {
    let (title, abridged) = book.title();
    let release_date = book.release_date.as_deref().and_then(book::loose_date);
    Payload {
        id: book.collection_id,
        title,
        abridged,
        year: release_date.as_deref().and_then(book::year_of),
        release_date,
        overview: book
            .description
            .as_deref()
            .map(book::strip_html)
            .filter(|s| !s.is_empty()),
        genres: book
            .primary_genre_name
            .iter()
            .filter(|g| !g.trim().is_empty())
            .cloned()
            .collect(),
        authors: book.authors(),
        publisher: book.copyright.as_deref().and_then(copyright_holder),
        artwork: book.artwork(),
    }
}

/// The holder a copyright line names: "© 2021 Audible Studios" is
/// "Audible Studios".
fn copyright_holder(line: &str) -> Option<String> {
    let rest = line.trim().trim_start_matches(['©', '℗']).trim_start();
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit()).trim();
    let rest = rest.trim_start_matches(['©', '℗']).trim();
    (!rest.is_empty() && rest.len() < line.trim().len()).then(|| rest.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &[u8] = include_bytes!("../fixtures/search_project_hail_mary.json");
    const LOOKUP: &[u8] = include_bytes!("../fixtures/lookup_1565808256.json");

    #[test]
    fn urls_search_the_audiobook_store() {
        assert_eq!(
            search_url("us", "Project Hail Mary", Some("Andy Weir")),
            "https://itunes.apple.com/search?term=Project%20Hail%20Mary%20Andy%20Weir&media=audiobook&entity=audiobook&country=us&limit=10"
        );
        assert_eq!(
            lookup_url("gb", 1565808256),
            "https://itunes.apple.com/lookup?id=1565808256&entity=audiobook&country=gb"
        );
        assert_eq!(country("GB"), "gb");
        assert_eq!(country("usa"), "us");
        assert_eq!(collection_id("1565808256"), Some(1565808256));
        assert_eq!(collection_id("x"), None);
    }

    #[test]
    fn titles_lose_the_unabridged_suffix() {
        let books = parse(SEARCH).unwrap();
        assert_eq!(books[0].title(), ("Project Hail Mary".into(), Some(false)));
        assert_eq!(books[1].title(), ("Project Hail Mary".into(), None));
    }

    #[test]
    fn confidence_stays_below_exact_unless_title_and_author_are() {
        let books = parse(SEARCH).unwrap();
        let hints = Hints::parse(&["author:Andy Weir".into()]);
        assert_eq!(books[0].confidence("Project Hail Mary", &hints), 1.0);
        assert!(books[2].confidence("Project Hail Mary", &hints) <= UNVERIFIED_CAP);
        let no_author = Hints::default();
        assert!(books[0].confidence("Project Hail Mary", &no_author) <= book::UNCONFIRMED_CAP);
        let close = Hints::parse(&["author:A. Weir".into()]);
        assert!(books[0].confidence("Project Hail Mary", &close) <= UNVERIFIED_CAP);
    }

    #[test]
    fn a_lookup_payload() {
        let books = parse(LOOKUP).unwrap();
        let p = payload(&books[0]);
        assert_eq!(p.id, 1565808256);
        assert_eq!(p.title, "Project Hail Mary");
        assert_eq!(p.abridged, Some(false));
        assert_eq!(p.release_date.as_deref(), Some("2021-05-04"));
        assert_eq!(p.year, Some(2021));
        assert_eq!(p.authors, ["Andy Weir"]);
        assert_eq!(p.publisher.as_deref(), Some("Audible Studios"));
        assert_eq!(p.genres, ["Sci-Fi & Fantasy"]);
        assert!(p.artwork.unwrap().ends_with("/3000x3000bb.jpg"));
        let overview = p.overview.unwrap();
        assert!(!overview.contains('<'));
        assert!(
            overview.contains("\n\nRyland Grace is the sole survivor"),
            "{overview}"
        );
        assert!(parse(b"nope").is_err());
    }

    #[test]
    fn joined_artists_split_into_authors() {
        let book = Audiobook {
            artist_name: Some("Neil Gaiman & Terry Pratchett".into()),
            ..Audiobook::default()
        };
        assert_eq!(book.authors(), ["Neil Gaiman", "Terry Pratchett"]);
        assert_eq!(
            copyright_holder("℗ 2010 Macmillan Audio").as_deref(),
            Some("Macmillan Audio")
        );
        assert_eq!(copyright_holder("©"), None);
    }
}
