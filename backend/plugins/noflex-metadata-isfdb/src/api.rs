// SPDX-License-Identifier: AGPL-3.0-only
//
// The Internet Speculative Fiction Database: request URLs and parsing, pure
// so it is testable off-target against recorded pages.
//
// ISFDB's web API (`/cgi-bin/rest/`) answers publications only: by ISBN or
// by record number, with no title record, series or tags. Those live on the
// site's own pages, so a fetch reads the publication from the API, its
// contents from the publication page (`pl.cgi`) to find the title record
// the book is, and that record's page (`title.cgi`) for its series, place,
// first publication and tags. Pages and API alike are ISO-8859-1.

use crate::book::{self, Hints};

pub const BASE: &str = "https://www.isfdb.org/cgi-bin";
/// ISFDB asks automated clients to identify themselves; the project's
/// contact channel is GitHub.
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";
/// Hosts a request may be redirected to: the site answers on both.
pub const HOSTS: &[&str] = &["www.isfdb.org", "isfdb.org"];

/// Title records: a book (or story) whatever its printing. A variant title
/// (a translation, a retitling) is issued as the title it's a variant of.
pub const ISFDB_TITLE: &str = "isfdb-title";
/// Publication records: one printing.
pub const ISFDB_PUBLICATION: &str = "isfdb-publication";
pub const ISFDB_AUTHOR: &str = "isfdb-author";
pub const ISFDB_SERIES: &str = "isfdb-series";
pub const ISBN: &str = "isbn";

/// ISFDB's tags are readers' and range from genre to trivia; the most used
/// few are what describe a book.
const MAX_GENRES: usize = 5;

/// What an id asks ISFDB for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Lookup {
    Isbn(String),
    Publication(u64),
    Title(u64),
}

impl Lookup {
    /// The lookup an external id names; `None` for one ISFDB can't answer,
    /// which the plugin answers `not-found` without a request.
    pub fn from_external(namespace: &str, value: &str) -> Option<Self> {
        match namespace {
            ISBN => book::isbn13(value).map(Self::Isbn),
            ISFDB_PUBLICATION => record_number(value).map(Self::Publication),
            ISFDB_TITLE => record_number(value).map(Self::Title),
            _ => None,
        }
    }

    /// What the scanner's hints let a search look up, best first.
    pub fn from_hints(hints: &Hints) -> Option<Self> {
        if let Some(isbn) = &hints.isbn {
            return Some(Self::Isbn(isbn.clone()));
        }
        let first = |namespace| hints.ids_in(namespace).find_map(record_number);
        first(ISFDB_PUBLICATION)
            .map(Self::Publication)
            .or_else(|| first(ISFDB_TITLE).map(Self::Title))
    }
}

/// A record number as ISFDB's URLs take it.
fn record_number(value: &str) -> Option<u64> {
    value.trim().parse().ok().filter(|n| *n > 0)
}

pub fn headers() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/xml, text/html".into()),
        ("user-agent".into(), USER_AGENT.into()),
    ]
}

pub fn isbn_url(isbn: &str) -> String {
    format!("{BASE}/rest/getpub.cgi?{isbn}")
}

pub fn publication_xml_url(record: u64) -> String {
    format!("{BASE}/rest/getpub_by_internal_ID.cgi?{record}")
}

pub fn publication_page_url(record: u64) -> String {
    format!("{BASE}/pl.cgi?{record}")
}

pub fn title_page_url(record: u64) -> String {
    format!("{BASE}/title.cgi?{record}")
}

/// ISO-8859-1 bytes as text: each byte is its own code point.
pub fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|b| char::from(*b)).collect()
}

/// ISFDB's dates: `2010-09-00` (day unknown), `1997-00-00`, `0000-00-00`
/// or "date unknown", as an ISO 8601 date as precise as known.
pub fn isfdb_date(raw: &str) -> Option<String> {
    let mut parts: Vec<&str> = raw.trim().split('-').collect();
    while parts.len() > 1 && parts.last().is_some_and(|p| p.trim_matches('0').is_empty()) {
        parts.pop();
    }
    let date = parts.join("-");
    if date.trim_matches('0').is_empty() {
        return None;
    }
    book::loose_date(&date).filter(|d| d.len() == date.len())
}

/// One publication, as the web API answers it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Publication {
    pub record: u64,
    pub title: String,
    pub authors: Vec<String>,
    pub date: Option<String>,
    /// ISBN-13.
    pub isbn: Option<String>,
    pub publisher: Option<String>,
    pub pages: Option<u32>,
    /// `NOVEL`, `COLLECTION`, `ANTHOLOGY`, `OMNIBUS`, `CHAPBOOK`, …
    pub kind: String,
}

/// The publications an API answer lists, best first: printings that say
/// when they came out before those that don't, otherwise in ISFDB's order.
pub fn parse_publications(body: &[u8]) -> Result<Vec<Publication>, String> {
    let text = latin1(body);
    // Cloudflare appends a script after the document.
    let end = text.find("</ISFDB>").ok_or("isfdb: not an API answer")?;
    let text = &text[..end];
    let mut out = Vec::new();
    for block in blocks(text, "Publication") {
        let Some(record) = element(block, "Record").as_deref().and_then(record_number) else {
            continue;
        };
        let pages = element(block, "Pages").and_then(|p| {
            // "xii+533": the numbered pages are the last part.
            p.rsplit('+')
                .next()
                .and_then(|n| n.trim().parse().ok())
                .filter(|n| *n > 0)
        });
        out.push(Publication {
            record,
            title: element(block, "Title").unwrap_or_default(),
            authors: blocks(block, "Author").map(clean).collect(),
            date: element(block, "Year").as_deref().and_then(isfdb_date),
            isbn: element(block, "Isbn").as_deref().and_then(book::isbn13),
            publisher: element(block, "Publisher"),
            pages,
            kind: element(block, "Type").unwrap_or_default(),
        });
    }
    out.sort_by_key(|p| p.date.is_none());
    Ok(out)
}

/// The inner text of each `<tag>…</tag>` in `xml`, in order.
fn blocks<'a>(xml: &'a str, tag: &str) -> impl Iterator<Item = &'a str> + 'a {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut rest = xml;
    std::iter::from_fn(move || {
        let start = rest.find(&open)? + open.len();
        let len = rest[start..].find(&close)?;
        let inner = &rest[start..start + len];
        rest = &rest[start + len + close.len()..];
        Some(inner)
    })
}

/// The first `<tag>`'s text, entities decoded and trimmed; `None` when
/// missing or empty.
fn element(xml: &str, tag: &str) -> Option<String> {
    blocks(xml, tag).next().map(clean).filter(|s| !s.is_empty())
}

fn clean(raw: &str) -> String {
    book::decode_entities(raw).trim().to_string()
}

/// Plain text of an HTML fragment, spaces collapsed.
fn text_of(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        out.push(' ');
        rest = rest[start..]
            .find('>')
            .map_or("", |end| &rest[start + end + 1..]);
    }
    out.push_str(rest);
    book::decode_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Each `<a href="…/{script}?{n}" …>{text}</a>` in `html`: the record
/// number and the link's text.
fn links<'a>(html: &'a str, script: &'a str) -> impl Iterator<Item = (u64, String)> + 'a {
    let needle = format!("/{script}?");
    let mut rest = html;
    std::iter::from_fn(move || {
        loop {
            let at = rest.find(&needle)? + needle.len();
            let after = &rest[at..];
            rest = after;
            let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
            let Some(record) = record_number(&digits) else {
                continue;
            };
            let Some(open_end) = after.find('>') else {
                continue;
            };
            let Some(close) = after[open_end..].find("</a>") else {
                continue;
            };
            let text = text_of(&after[open_end + 1..open_end + close]);
            return Some((record, text));
        }
    })
}

/// One entry of a publication page's contents.
#[derive(Debug, Clone, PartialEq)]
pub struct Content {
    pub title_record: u64,
    pub title: String,
    /// "novel", "short fiction", "interior artwork", …
    pub kind: String,
}

/// The title record a publication is, from its page's contents: the entry
/// of the publication's own type (a novel's novel), else the one named
/// like it. `None` when the page lists neither.
pub fn parse_reference_title(page: &[u8], publication: &Publication) -> Option<Content> {
    let page = latin1(page);
    let start = page.find("<h2>Contents")?;
    let contents = &page[start..];
    let contents = &contents[..contents.find("</ul>").unwrap_or(contents.len())];
    let entries: Vec<Content> = contents
        .split("<li>")
        .skip(1)
        .filter_map(|item| {
            let (title_record, title) = links(item, "title.cgi").next()?;
            // "19 • The Way of Kings • [The Stormlight Archive • 1] •
            // (2010) • novel by Brandon Sanderson": the type is last, before
            // its credits.
            let text = text_of(item);
            let last = text.rsplit('\u{2022}').next().unwrap_or_default();
            let kind = last.split(" by ").next().unwrap_or_default().trim();
            Some(Content {
                title_record,
                title,
                kind: kind.to_lowercase(),
            })
        })
        .collect();
    let wanted = publication.kind.to_lowercase();
    let wanted = match wanted.as_str() {
        // A chapbook holds a story; ISFDB's own kinds are the rest.
        "chapbook" => "short fiction",
        "nonfiction" => "nonfiction",
        other => other,
    };
    let named = book::fold(&publication.title);
    entries
        .iter()
        .find(|c| c.kind == wanted && book::fold(&c.title) == named)
        .or_else(|| entries.iter().find(|c| c.kind == wanted))
        .or_else(|| entries.iter().find(|c| book::fold(&c.title) == named))
        .cloned()
}

/// A title record, from its page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Title {
    pub record: u64,
    pub title: String,
    /// The title this is a variant of (a translation, a retitling), and
    /// that title's year: the work it is.
    pub variant_of: Option<(u64, Option<i32>)>,
    pub authors: Vec<(u64, String)>,
    pub date: Option<String>,
    pub kind: Option<String>,
    /// The series, its record, and this title's place in it.
    pub series: Option<(u64, String, Option<String>)>,
    pub language: Option<String>,
    pub tags: Vec<String>,
}

impl Title {
    /// The record that names the work: the title this one is a variant of,
    /// or this one.
    pub fn work_record(&self) -> u64 {
        self.variant_of.map_or(self.record, |(record, _)| record)
    }

    /// When the work was first published: the parent's year for a variant,
    /// whose own date is the translation's or retitling's.
    pub fn first_published(&self) -> Option<String> {
        match self.variant_of {
            Some((_, year)) => year.map(|y| format!("{y:04}")),
            None => self.date.clone(),
        }
    }
}

/// The HTML after `<b>{label}:</b>` in `html`, up to the next field.
fn field<'a>(html: &'a str, label: &str) -> Option<&'a str> {
    let marker = format!("<b>{label}:</b>");
    let start = html.find(&marker)? + marker.len();
    let rest = &html[start..];
    let end = ["<br>", "<b>", "<div"]
        .iter()
        .filter_map(|stop| rest.find(stop))
        .min()
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// A title record's page, or `None` when it isn't one.
pub fn parse_title(page: &[u8]) -> Option<Title> {
    let page = latin1(page);
    let start = page.find("<b>Title Record # </b>")?;
    // The record's own box: its fields end with the box's closing tag.
    let box_start = page[..start]
        .rfind("<div class=\"ContentBox\">")
        .unwrap_or(0);
    let body = &page[box_start..];
    let body = match body.find("Current Tags:") {
        Some(tags) => &body[..tags + body[tags..].find("</div>").unwrap_or(body.len() - tags)],
        None => &body[..body.find("</div>\n<div").unwrap_or(body.len())],
    };
    let record_text = &page[start + "<b>Title Record # </b>".len()..];
    let record: String = record_text
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let record = record_number(&record)?;
    let title = field(body, "Title")
        .map(|html| text_of(html.split("<span").next().unwrap_or(html)))
        .filter(|t| !t.is_empty())?;
    let authors_html = field(body, "Author").or_else(|| field(body, "Authors"));
    let authors = authors_html
        .map(|html| links(html, "ea.cgi").collect())
        .unwrap_or_default();
    let variant_of = body
        .find("<b>Variant Title of:</b>")
        .map(|at| &body[at..])
        .and_then(|html| {
            let (record, _) = links(html, "title.cgi").next()?;
            // "… Dune</a> [English] (1965)"
            let year = html
                .split("</a>")
                .nth(1)
                .and_then(|after| after.split('(').nth(1))
                .and_then(|y| y.get(..4))
                .and_then(|y| y.parse().ok())
                .filter(|y| *y > 0);
            Some((record, year))
        });
    let series = field(body, "Series").and_then(|html| {
        let (record, name) = links(html, "pe.cgi").next()?;
        let position = field(body, "Series Number")
            .map(text_of)
            .as_deref()
            .and_then(book::series_position);
        Some((record, name, position))
    });
    let tags = field(body, "Current Tags")
        .map(|html| {
            links(html, "tag.cgi")
                .map(|(_, tag)| tag)
                .filter(|t| !t.is_empty())
                .take(MAX_GENRES)
                .collect()
        })
        .unwrap_or_default();
    Some(Title {
        record,
        title,
        variant_of,
        authors,
        date: field(body, "Date")
            .map(text_of)
            .as_deref()
            .and_then(isfdb_date),
        kind: field(body, "Type").map(text_of).filter(|t| !t.is_empty()),
        series,
        language: field(body, "Language")
            .map(text_of)
            .as_deref()
            .and_then(book::iso639_1),
        tags,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub name: String,
    /// ISFDB's author record.
    pub record: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub position: Option<String>,
    pub record: u64,
}

/// What a fetch answers, before the WIT glue.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Payload {
    /// `(namespace, value)`.
    pub ids: Vec<(&'static str, String)>,
    pub title: String,
    pub people: Vec<Person>,
    pub year: Option<i32>,
    /// The publication's, when the id named one.
    pub release_date: Option<String>,
    pub original_publication_date: Option<String>,
    pub genres: Vec<String>,
    pub series: Vec<Series>,
    pub publisher: Option<String>,
    pub page_count: Option<u32>,
    pub language: Option<String>,
}

/// The payload for a publication (when the id named one), the title record
/// it is (when its page could be read), or both. `asked_isbn` is the ISBN
/// the lookup was by: the only ISBN the answer may carry, as the host pairs
/// a book's formats by ISBN. `None` without either.
pub fn payload(
    publication: Option<&Publication>,
    title: Option<&Title>,
    asked_isbn: Option<&str>,
) -> Option<Payload> {
    if publication.is_none() && title.is_none() {
        return None;
    }
    let mut out = Payload::default();
    if let Some(isbn) = asked_isbn {
        out.ids.push((ISBN, isbn.to_string()));
    }
    if let Some(publication) = publication {
        out.ids
            .push((ISFDB_PUBLICATION, publication.record.to_string()));
        if asked_isbn.is_none()
            && let Some(isbn) = &publication.isbn
        {
            out.ids.push((ISBN, isbn.clone()));
        }
        out.title = publication.title.clone();
        out.people = publication
            .authors
            .iter()
            .map(|name| Person {
                name: name.clone(),
                record: None,
            })
            .collect();
        out.release_date = publication.date.clone();
        out.publisher = publication.publisher.clone();
        out.page_count = publication.pages;
    }
    if let Some(title) = title {
        out.ids.push((ISFDB_TITLE, title.work_record().to_string()));
        out.title = title.title.clone();
        if !title.authors.is_empty() {
            out.people = title
                .authors
                .iter()
                .map(|(record, name)| Person {
                    name: name.clone(),
                    record: Some(*record),
                })
                .collect();
        }
        out.original_publication_date = title.first_published();
        out.genres = title.tags.clone();
        out.language = title.language.clone();
        out.series = title
            .series
            .iter()
            .map(|(record, name, position)| Series {
                name: name.clone(),
                position: position.clone(),
                record: *record,
            })
            .collect();
    }
    out.year = out
        .original_publication_date
        .as_deref()
        .or(out.release_date.as_deref())
        .and_then(book::year_of);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAY_OF_KINGS: &[u8] = include_bytes!("../fixtures/getpub_9780765326355.xml");
    const DUNE: &[u8] = include_bytes!("../fixtures/getpub_9780441172719.xml");
    const UNKNOWN: &[u8] = include_bytes!("../fixtures/getpub_9780141439518.xml");
    const WAY_OF_KINGS_PAGE: &[u8] = include_bytes!("../fixtures/pl_323722.html");
    const DUNE_PAGE: &[u8] = include_bytes!("../fixtures/pl_11577.html");
    const WAY_OF_KINGS_TITLE: &[u8] = include_bytes!("../fixtures/title_1139069.html");
    const DUNE_TITLE: &[u8] = include_bytes!("../fixtures/title_2036.html");
    const DIUNA_TITLE: &[u8] = include_bytes!("../fixtures/title_1442267.html");

    #[test]
    fn ids_name_lookups_and_others_need_no_request() {
        assert_eq!(
            Lookup::from_external("isbn", "0-441-17271-7"),
            Some(Lookup::Isbn("9780441172719".into()))
        );
        assert_eq!(
            Lookup::from_external(ISFDB_TITLE, "2036"),
            Some(Lookup::Title(2036))
        );
        assert_eq!(
            Lookup::from_external(ISFDB_PUBLICATION, "11577"),
            Some(Lookup::Publication(11577))
        );
        assert_eq!(Lookup::from_external(ISFDB_TITLE, "../x"), None);
        assert_eq!(Lookup::from_external("open-library", "works/OL1W"), None);
        assert_eq!(Lookup::from_external("asin", "B003ZWFO7E"), None);

        let hints = Hints::parse(&["isfdb-title:1139069".into()]);
        assert_eq!(Lookup::from_hints(&hints), Some(Lookup::Title(1139069)));
        let hints = Hints::parse(&["isfdb-title:1".into(), "isbn:9780765326355".into()]);
        assert_eq!(
            Lookup::from_hints(&hints),
            Some(Lookup::Isbn("9780765326355".into()))
        );
        assert_eq!(Lookup::from_hints(&Hints::default()), None);
        assert_eq!(
            isbn_url("9780441172719"),
            "https://www.isfdb.org/cgi-bin/rest/getpub.cgi?9780441172719"
        );
    }

    #[test]
    fn dates_drop_unknown_parts() {
        assert_eq!(isfdb_date("2010-09-00").as_deref(), Some("2010-09"));
        assert_eq!(isfdb_date("1997-00-00").as_deref(), Some("1997"));
        assert_eq!(isfdb_date("1965-12-01").as_deref(), Some("1965-12-01"));
        assert_eq!(isfdb_date("0000-00-00"), None);
        assert_eq!(isfdb_date("date unknown"), None);
    }

    #[test]
    fn publications_parse_and_dated_printings_lead() {
        let pubs = parse_publications(WAY_OF_KINGS).unwrap();
        assert_eq!(pubs.len(), 2);
        let first = &pubs[0];
        assert_eq!(first.record, 323722);
        assert_eq!(first.title, "The Way of Kings");
        assert_eq!(first.authors, ["Brandon Sanderson"]);
        assert_eq!(first.date.as_deref(), Some("2010-09"));
        assert_eq!(first.isbn.as_deref(), Some("9780765326355"));
        assert_eq!(first.publisher.as_deref(), Some("Tor"));
        assert_eq!(first.pages, Some(1007));
        assert_eq!(first.kind, "NOVEL");
        assert_eq!(pubs[1].date, None);

        let dune = parse_publications(DUNE).unwrap();
        assert_eq!(dune.len(), 8);
        assert!(dune[0].date.is_some());
        assert!(parse_publications(UNKNOWN).unwrap().is_empty());
        assert!(parse_publications(b"<html>challenge</html>").is_err());
    }

    #[test]
    fn a_publication_page_names_its_novel_not_its_maps() {
        let pubs = parse_publications(WAY_OF_KINGS).unwrap();
        let reference = parse_reference_title(WAY_OF_KINGS_PAGE, &pubs[0]).unwrap();
        assert_eq!(
            reference,
            Content {
                title_record: 1139069,
                title: "The Way of Kings".into(),
                kind: "novel".into(),
            }
        );
        let dune = parse_publications(DUNE).unwrap();
        let reference = parse_reference_title(DUNE_PAGE, &dune[0]).unwrap();
        assert_eq!(reference.title_record, 2036, "not the cover art's 670193");
        assert_eq!(parse_reference_title(b"<html></html>", &dune[0]), None);
    }

    #[test]
    fn title_pages_carry_series_and_place() {
        let title = parse_title(WAY_OF_KINGS_TITLE).unwrap();
        assert_eq!(title.record, 1139069);
        assert_eq!(title.title, "The Way of Kings");
        assert_eq!(title.authors, [(32726, "Brandon Sanderson".to_string())]);
        assert_eq!(title.date.as_deref(), Some("2010-08-31"));
        assert_eq!(title.kind.as_deref(), Some("NOVEL"));
        assert_eq!(
            title.series,
            Some((28101, "The Stormlight Archive".into(), Some("1".into())))
        );
        assert_eq!(title.language.as_deref(), Some("en"));
        assert_eq!(title.tags, ["fantasy"]);
        assert_eq!(title.variant_of, None);

        let dune = parse_title(DUNE_TITLE).unwrap();
        assert_eq!(dune.series, Some((869, "Dune".into(), Some("1".into()))));
        assert_eq!(dune.tags.first().map(String::as_str), Some("space opera"));
        assert!(dune.tags.len() <= MAX_GENRES);
        assert_eq!(parse_title(b"<html>nothing</html>"), None);
    }

    #[test]
    fn a_translation_names_the_work_it_translates() {
        let diuna = parse_title(DIUNA_TITLE).unwrap();
        assert_eq!(diuna.title, "Diuna");
        assert_eq!(diuna.variant_of, Some((2036, Some(1965))));
        assert_eq!(diuna.work_record(), 2036);
        assert_eq!(diuna.first_published().as_deref(), Some("1965"));
        assert_eq!(diuna.language.as_deref(), Some("pl"));
        assert_eq!(diuna.series.map(|s| s.0), Some(869));
    }

    #[test]
    fn a_payload_carries_only_the_asked_isbn() {
        let pubs = parse_publications(WAY_OF_KINGS).unwrap();
        let title = parse_title(WAY_OF_KINGS_TITLE).unwrap();
        let p = payload(Some(&pubs[0]), Some(&title), Some("9780765326355")).unwrap();
        assert_eq!(
            p.ids,
            [
                (ISBN, "9780765326355".to_string()),
                (ISFDB_PUBLICATION, "323722".to_string()),
                (ISFDB_TITLE, "1139069".to_string()),
            ]
        );
        assert_eq!(p.title, "The Way of Kings");
        assert_eq!(p.people[0].record, Some(32726));
        assert_eq!(p.year, Some(2010));
        assert_eq!(p.release_date.as_deref(), Some("2010-09"));
        assert_eq!(p.original_publication_date.as_deref(), Some("2010-08-31"));
        assert_eq!(
            p.series,
            [Series {
                name: "The Stormlight Archive".into(),
                position: Some("1".into()),
                record: 28101,
            }]
        );
        assert_eq!(p.page_count, Some(1007));

        let by_title = payload(None, Some(&title), None).unwrap();
        assert_eq!(by_title.ids, [(ISFDB_TITLE, "1139069".to_string())]);
        assert_eq!(by_title.release_date, None);

        let pub_only = payload(Some(&pubs[0]), None, None).unwrap();
        assert_eq!(
            pub_only.ids,
            [
                (ISFDB_PUBLICATION, "323722".to_string()),
                (ISBN, "9780765326355".to_string()),
            ]
        );
        assert!(pub_only.series.is_empty());
        assert_eq!(payload(None, None, None), None);
    }
}
