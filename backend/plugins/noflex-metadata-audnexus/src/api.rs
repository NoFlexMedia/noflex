// SPDX-License-Identifier: AGPL-3.0-only
//
// Audnexus (api.audnex.us): request URLs and response parsing, pure so it is
// testable off-target against recorded fixtures.
//
// Audnexus mirrors Audible's catalogue by ASIN: a book, its chapters, an
// author. It has no title search, so a recording is found only by the ASIN
// its files or another provider carry. A book it hasn't cached it fetches
// from Audible on the spot, which can fail or time out; that's an outage of
// the moment, never an answer about the book.

use serde::Deserialize;

use crate::book::{self, Evidence, Hints};

pub const BASE: &str = "https://api.audnex.us";
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";
/// Where covers and author photos live.
pub const IMAGE_HOSTS: &[&str] = &["m.media-amazon.com", "images-na.ssl-images-amazon.com"];

pub const AUTHOR_NAMESPACE: &str = "audnexus-author";
pub const SERIES_NAMESPACE: &str = "audnexus-series";
const MAX_GENRES: usize = 10;

/// One of Audible's storefronts, whose catalogues differ; Audnexus serves
/// each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Us,
    Uk,
    Ca,
    Au,
    De,
    Fr,
    It,
    Es,
    In,
    Jp,
}

impl Region {
    /// The `region` setting's value; an unknown one is the US store's.
    pub fn parse(code: &str) -> Self {
        match code.trim().to_ascii_lowercase().as_str() {
            "uk" | "gb" => Self::Uk,
            "ca" => Self::Ca,
            "au" => Self::Au,
            "de" => Self::De,
            "fr" => Self::Fr,
            "it" => Self::It,
            "es" => Self::Es,
            "in" => Self::In,
            "jp" => Self::Jp,
            _ => Self::Us,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Us => "us",
            Self::Uk => "uk",
            Self::Ca => "ca",
            Self::Au => "au",
            Self::De => "de",
            Self::Fr => "fr",
            Self::It => "it",
            Self::Es => "es",
            Self::In => "in",
            Self::Jp => "jp",
        }
    }
}

pub fn headers() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/json".into()),
        ("user-agent".into(), USER_AGENT.into()),
    ]
}

/// An ASIN as Audible writes it, or `None` for anything else.
pub fn asin(raw: &str) -> Option<String> {
    let asin = raw.trim().to_ascii_uppercase();
    (asin.len() == 10 && asin.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(asin)
}

pub fn book_url(region: Region, asin: &str) -> String {
    format!("{BASE}/books/{asin}?region={}", region.code())
}

pub fn chapters_url(region: Region, asin: &str) -> String {
    format!("{BASE}/books/{asin}/chapters?region={}", region.code())
}

pub fn author_url(region: Region, asin: &str) -> String {
    format!("{BASE}/authors/{asin}?region={}", region.code())
}

/// A cover at picker size. Amazon's image URLs carry their size before the
/// extension, and a bare one is the original.
pub fn preview_url(url: &str) -> String {
    match url.rsplit_once('.') {
        Some((stem, ext)) if !stem.contains("._") => format!("{stem}._SL500_.{ext}"),
        _ => url.to_string(),
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Contributor {
    asin: Option<String>,
    name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SeriesRef {
    asin: Option<String>,
    name: String,
    position: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Genre {
    name: String,
    /// `genre` (the top of Audible's tree) or `tag`.
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Ratings {
    /// A decimal in a string.
    value: Option<String>,
    num_ratings: Option<u64>,
}

/// A book as Audnexus answers `/books/{asin}`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Book {
    pub asin: String,
    title: Option<String>,
    subtitle: Option<String>,
    authors: Vec<Contributor>,
    narrators: Vec<Contributor>,
    series_primary: Option<SeriesRef>,
    series_secondary: Option<SeriesRef>,
    publisher_name: Option<String>,
    release_date: Option<String>,
    language: Option<String>,
    format_type: Option<String>,
    runtime_length_min: Option<i64>,
    summary: Option<String>,
    description: Option<String>,
    genres: Vec<Genre>,
    isbn: Option<String>,
    image: Option<String>,
    ratings: Option<Ratings>,
    copyright: Option<i32>,
}

impl Book {
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref().filter(|t| !t.trim().is_empty())
    }

    pub fn runtime_ms(&self) -> Option<i64> {
        self.runtime_length_min
            .filter(|m| *m > 0)
            .map(|m| m * 60_000)
    }

    fn release_date(&self) -> Option<String> {
        self.release_date.as_deref().and_then(book::loose_date)
    }

    pub fn year(&self) -> Option<i32> {
        self.release_date().as_deref().and_then(book::year_of)
    }

    fn names(people: &[Contributor]) -> Vec<String> {
        people.iter().map(|p| p.name.clone()).collect()
    }

    /// How well this recording answers a search for `title` with `hints`.
    pub fn evidence(&self, title: &str, hints: &Hints) -> Evidence {
        let own = self.title().unwrap_or_default();
        let full = match &self.subtitle {
            Some(sub) => format!("{own}: {sub}"),
            None => own.to_string(),
        };
        let narrator = book::names_match(&hints.narrators, &Self::names(&self.narrators))
            .filter(|_| !self.narrators.is_empty());
        let language_matches = hints
            .language
            .as_deref()
            .zip(self.language.as_deref().and_then(book::iso639_1))
            .map(|(wanted, own)| wanted == own);
        Evidence {
            title: book::title_similarity(title, own).max(book::title_similarity(title, &full)),
            author: book::names_match(&hints.authors, &Self::names(&self.authors)),
            narrator,
            language_matches,
            runtime_delta_ms: hints
                .duration_ms
                .zip(self.runtime_ms())
                .map(|(wanted, own)| own - wanted),
        }
    }

    /// Its cover at full size.
    pub fn cover(&self) -> Option<String> {
        self.image
            .as_deref()
            .filter(|url| url.starts_with("https://"))
            .map(str::to_string)
    }
}

/// The book, or `None` when Audnexus says it isn't in that storefront.
///
/// # Errors
/// The body isn't a book.
pub fn parse_book(body: &[u8]) -> Result<Option<Book>, String> {
    let book: Book = serde_json::from_slice(body).map_err(|e| format!("book json: {e}"))?;
    Ok(Some(book).filter(|b| b.title().is_some() && asin(&b.asin).is_some()))
}

/// A chapter as Audnexus times it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    pub title: String,
    pub start_ms: i64,
    pub length_ms: i64,
}

/// A recording's chapters and the runtime they're timed for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapters {
    pub chapters: Vec<Chapter>,
    pub runtime_ms: Option<i64>,
    /// Audible's brand intro and outro, which a trimmed file lacks.
    pub lead_in_ms: Option<i64>,
    pub lead_out_ms: Option<i64>,
}

/// Audnexus's chapters, already flat. Audible's files open with a few
/// seconds of "This is Audible" (`brandIntroDurationMs`) and close with an
/// outro, both inside the first and last chapters and the runtime, so the
/// host shifts them for a recording that was stripped of both.
///
/// # Errors
/// The body isn't a chapter listing.
pub fn parse_chapters(body: &[u8]) -> Result<Option<Chapters>, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Mark {
        #[serde(default)]
        title: String,
        start_offset_ms: i64,
        length_ms: i64,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Response {
        #[serde(default)]
        chapters: Vec<Mark>,
        runtime_length_ms: Option<i64>,
        brand_intro_duration_ms: Option<i64>,
        brand_outro_duration_ms: Option<i64>,
    }
    let response: Response =
        serde_json::from_slice(body).map_err(|e| format!("chapters json: {e}"))?;
    let chapters: Vec<Chapter> = response
        .chapters
        .into_iter()
        .filter(|c| c.length_ms > 0 && c.start_offset_ms >= 0)
        .map(|c| Chapter {
            title: c.title.trim().to_string(),
            start_ms: c.start_offset_ms,
            length_ms: c.length_ms,
        })
        .collect();
    // Without the runtime they're timed for, chapters can't be checked
    // against a file; the last one's end is that runtime.
    let runtime_ms = response
        .runtime_length_ms
        .filter(|r| *r > 0)
        .or_else(|| chapters.iter().map(|c| c.start_ms + c.length_ms).max());
    Ok((!chapters.is_empty()).then_some(Chapters {
        chapters,
        runtime_ms,
        lead_in_ms: response.brand_intro_duration_ms.filter(|ms| *ms > 0),
        lead_out_ms: response.brand_outro_duration_ms.filter(|ms| *ms > 0),
    }))
}

/// An author as Audnexus answers `/authors/{asin}`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Author {
    pub asin: String,
    pub name: String,
    description: Option<String>,
    image: Option<String>,
}

impl Author {
    pub fn photo(&self) -> Option<String> {
        self.image
            .as_deref()
            .filter(|url| url.starts_with("https://"))
            .map(str::to_string)
    }

    pub fn biography(&self) -> Option<String> {
        self.description
            .as_deref()
            .map(book::strip_html)
            .filter(|s| !s.is_empty())
    }
}

/// # Errors
/// The body isn't an author.
pub fn parse_author(body: &[u8]) -> Result<Author, String> {
    serde_json::from_slice(body).map_err(|e| format!("author json: {e}"))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub name: String,
    pub role: &'static str,
    /// An Audible author ASIN.
    pub asin: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub position: Option<String>,
    pub asin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Payload {
    pub asin: String,
    /// The recording's own ISBN.
    pub isbn: Option<String>,
    pub title: String,
    pub subtitle: Option<String>,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub overview: Option<String>,
    pub runtime_ms: Option<i64>,
    pub genres: Vec<String>,
    pub people: Vec<Person>,
    pub series: Vec<Series>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub abridged: Option<bool>,
    pub dramatized: bool,
    pub chapters: Option<Chapters>,
    pub cover: Option<String>,
    /// Audible listeners' average, out of 5, and how many.
    pub rating: Option<(f32, u64)>,
}

pub fn payload(book: &Book, chapters: Option<Chapters>) -> Payload {
    let mut people: Vec<Person> = Vec::new();
    for (list, role) in [(&book.authors, "Author"), (&book.narrators, "Narrator")] {
        for contributor in list {
            let name = contributor.name.trim();
            if !name.is_empty() && !people.iter().any(|p| p.name == name && p.role == role) {
                people.push(Person {
                    name: name.to_string(),
                    role,
                    // Narrators are listed by name only.
                    asin: contributor.asin.as_deref().and_then(asin),
                });
            }
        }
    }

    // The primary series is the numbered one ("The Stormlight Archive", 1);
    // the secondary the universe it's set in ("The Cosmere").
    let series = [&book.series_primary, &book.series_secondary]
        .into_iter()
        .flatten()
        .filter(|s| !s.name.trim().is_empty())
        .map(|s| Series {
            name: s.name.trim().to_string(),
            position: s.position.as_deref().and_then(book::series_position),
            asin: s.asin.as_deref().and_then(asin),
        })
        .collect();

    let mut genres: Vec<String> = Vec::new();
    // Audible's top-level genres first, then its finer tags.
    for kind in ["genre", "tag"] {
        for genre in book.genres.iter().filter(|g| g.kind == kind) {
            let name = genre.name.trim();
            if !name.is_empty() && !genres.iter().any(|g| g == name) {
                genres.push(name.to_string());
            }
        }
    }
    genres.truncate(MAX_GENRES);

    let overview = book
        .summary
        .as_deref()
        .or(book.description.as_deref())
        .map(book::strip_html)
        .filter(|s| !s.is_empty());
    let abridged = match book.format_type.as_deref() {
        Some("abridged") => Some(true),
        Some("unabridged") => Some(false),
        _ => None,
    };
    let says = |s: Option<&str>| {
        s.is_some_and(|s| {
            let s = s.to_lowercase();
            s.contains("dramati") || s.contains("full cast") || s.contains("full-cast")
        })
    };
    let release_date = book.release_date();
    Payload {
        asin: book.asin.trim().to_ascii_uppercase(),
        isbn: book.isbn.as_deref().and_then(book::isbn13),
        title: book.title().unwrap_or_default().trim().to_string(),
        subtitle: book::non_empty(book.subtitle.as_deref()),
        // Audible knows the recording's release, and the copyright year of
        // the text, which is the better year for the book.
        year: book
            .copyright
            .filter(|y| (1000..=9999).contains(y))
            .or_else(|| release_date.as_deref().and_then(book::year_of)),
        release_date,
        overview,
        // The chapter listing's runtime is to the millisecond.
        runtime_ms: chapters
            .as_ref()
            .and_then(|c| c.runtime_ms)
            .or_else(|| book.runtime_ms()),
        genres,
        people,
        series,
        publisher: book::non_empty(book.publisher_name.as_deref()),
        language: book.language.as_deref().and_then(book::iso639_1),
        abridged,
        dramatized: says(book.title.as_deref())
            || says(book.subtitle.as_deref())
            || says(book.format_type.as_deref()),
        chapters,
        cover: book.cover(),
        rating: book
            .ratings
            .as_ref()
            .and_then(|r| {
                let value: f32 = r.value.as_deref()?.trim().parse().ok()?;
                Some((value, r.num_ratings?))
            })
            .filter(|(value, votes)| *votes > 0 && (0.0..=5.0).contains(value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAY_OF_KINGS: &[u8] = include_bytes!("../fixtures/book_B003ZWFO7E.json");
    const HAIL_MARY: &[u8] = include_bytes!("../fixtures/book_B08G9PRS1K.json");
    const WAY_OF_KINGS_CHAPTERS: &[u8] = include_bytes!("../fixtures/chapters_B003ZWFO7E.json");
    const HAIL_MARY_CHAPTERS: &[u8] = include_bytes!("../fixtures/chapters_B08G9PRS1K.json");
    const AUTHOR: &[u8] = include_bytes!("../fixtures/author_B00G0WYW92.json");
    const UNAVAILABLE: &[u8] = include_bytes!("../fixtures/error_region_unavailable.json");

    #[test]
    fn urls_name_the_region() {
        assert_eq!(
            book_url(Region::parse("uk"), "B003ZWFO7E"),
            "https://api.audnex.us/books/B003ZWFO7E?region=uk"
        );
        assert_eq!(
            chapters_url(Region::Jp, "B003ZWFO7E"),
            "https://api.audnex.us/books/B003ZWFO7E/chapters?region=jp"
        );
        assert_eq!(
            author_url(Region::parse("nonsense"), "B00G0WYW92"),
            "https://api.audnex.us/authors/B00G0WYW92?region=us"
        );
        assert_eq!(asin(" b08g9prs1k ").as_deref(), Some("B08G9PRS1K"));
        assert_eq!(asin("../etc/x"), None);
        assert_eq!(
            preview_url("https://m.media-amazon.com/images/I/91iPex6QO8L.jpg"),
            "https://m.media-amazon.com/images/I/91iPex6QO8L._SL500_.jpg"
        );
    }

    #[test]
    fn a_book_carries_narrators_series_chapters_and_its_ids() {
        let book = parse_book(WAY_OF_KINGS).unwrap().unwrap();
        let chapters = parse_chapters(WAY_OF_KINGS_CHAPTERS).unwrap();
        let p = payload(&book, chapters);
        assert_eq!(p.asin, "B003ZWFO7E");
        assert_eq!(p.isbn.as_deref(), Some("9781427209764"));
        assert_eq!(p.title, "The Way of Kings");
        assert_eq!(
            p.subtitle.as_deref(),
            Some("Book One of the Stormlight Archive")
        );
        assert_eq!(p.year, Some(2010));
        assert_eq!(p.release_date.as_deref(), Some("2010-08-31"));
        assert_eq!(p.publisher.as_deref(), Some("Macmillan Audio"));
        assert_eq!(p.language.as_deref(), Some("en"));
        assert_eq!(p.abridged, Some(false));
        assert_eq!(
            p.people
                .iter()
                .map(|x| (x.name.as_str(), x.role, x.asin.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("Brandon Sanderson", "Author", Some("B001IGFHW6")),
                ("Michael Kramer", "Narrator", None),
                ("Kate Reading", "Narrator", None),
            ]
        );
        assert_eq!(
            p.series,
            [
                Series {
                    name: "The Stormlight Archive".into(),
                    position: Some("1".into()),
                    asin: Some("B006K1RP8I".into()),
                },
                Series {
                    name: "The Cosmere".into(),
                    position: None,
                    asin: Some("B0DMXTJ8WH".into()),
                },
            ]
        );
        assert_eq!(p.genres[0], "Science Fiction & Fantasy");
        assert!(p.genres.contains(&"Epic".to_string()));
        let overview = p.overview.unwrap();
        assert!(
            !overview.contains('<') && overview.contains("Roshar"),
            "{overview}"
        );
        let (avg, votes) = p.rating.unwrap();
        assert!((avg - 4.8).abs() < 1e-6 && votes > 100_000);
        assert_eq!(
            p.cover.as_deref(),
            Some("https://m.media-amazon.com/images/I/91iPex6QO8L.jpg")
        );

        let chapters = p.chapters.unwrap();
        assert_eq!(chapters.lead_in_ms, Some(3970));
        assert_eq!(chapters.lead_out_ms, Some(4945));
        assert_eq!(chapters.chapters[0].title, "Opening Credits");
        assert_eq!(p.runtime_ms, chapters.runtime_ms);
    }

    #[test]
    fn chapters_without_brand_sounds_carry_no_lead() {
        let chapters = parse_chapters(HAIL_MARY_CHAPTERS).unwrap().unwrap();
        assert_eq!(chapters.runtime_ms, Some(58_244_201));
        assert_eq!((chapters.lead_in_ms, chapters.lead_out_ms), (None, None));
        assert!(
            chapters
                .chapters
                .windows(2)
                .all(|w| w[0].start_ms + w[0].length_ms == w[1].start_ms)
        );
        assert_eq!(parse_chapters(br#"{"chapters":[]}"#).unwrap(), None);
    }

    #[test]
    fn an_asin_scores_by_runtime_title_and_author() {
        let book = parse_book(HAIL_MARY).unwrap().unwrap();
        let hints = Hints::parse(&["author:Andy Weir".into(), "duration-ms:58200000".into()]);
        assert_eq!(book.evidence("Project Hail Mary", &hints).confidence(), 1.0);
        let wrong = Hints::parse(&["author:Andy Weir".into(), "duration-ms:30000000".into()]);
        assert!(book.evidence("Project Hail Mary", &wrong).confidence() < 0.5);
        assert!(payload(&book, None).series.is_empty());
    }

    #[test]
    fn an_unavailable_book_is_none_and_authors_have_photos() {
        assert!(parse_book(UNAVAILABLE).unwrap().is_none());
        assert!(parse_book(b"{").is_err());
        let author = parse_author(AUTHOR).unwrap();
        assert_eq!(author.name, "Andy Weir");
        assert!(
            author
                .photo()
                .unwrap()
                .starts_with("https://images-na.ssl-images-amazon.com/")
        );
        assert!(author.biography().unwrap().starts_with("ANDY WEIR"));
    }
}
