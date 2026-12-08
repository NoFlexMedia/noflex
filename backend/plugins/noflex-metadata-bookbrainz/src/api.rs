// SPDX-License-Identifier: AGPL-3.0-only
//
// BookBrainz's web service (api.bookbrainz.org/1): request URLs and
// response parsing, pure so it is testable off-target against recorded
// fixtures.
//
// Entities are named by BBIDs (UUIDs). A work's authors and series come
// from browsing them by the work; an edition names its work through a
// "Contains" relationship. The web service doesn't say where a work falls
// in a series, so its series are unnumbered.

use serde::Deserialize;

use crate::book;

pub const API: &str = "https://api.bookbrainz.org/1";
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";

pub const WORK: &str = "bookbrainz-work";
pub const EDITION: &str = "bookbrainz-edition";
pub const SERIES: &str = "bookbrainz-series";
pub const AUTHOR: &str = "bookbrainz-author";

pub fn headers() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/json".into()),
        ("user-agent".into(), USER_AGENT.into()),
    ]
}

/// A BBID, lower-cased, or `None` for anything else.
pub fn bbid(raw: &str) -> Option<String> {
    let raw = raw.trim().to_ascii_lowercase();
    let ok = raw.len() == 36
        && raw.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
    ok.then_some(raw)
}

pub fn work_url(bbid: &str) -> String {
    format!("{API}/work/{bbid}")
}

pub fn work_identifiers_url(bbid: &str) -> String {
    format!("{API}/work/{bbid}/identifiers")
}

pub fn authors_of_work_url(bbid: &str) -> String {
    format!("{API}/author?work={bbid}")
}

pub fn series_of_work_url(bbid: &str) -> String {
    format!("{API}/series?work={bbid}")
}

pub fn edition_url(bbid: &str) -> String {
    format!("{API}/edition/{bbid}")
}

pub fn edition_identifiers_url(bbid: &str) -> String {
    format!("{API}/edition/{bbid}/identifiers")
}

pub fn works_of_edition_url(bbid: &str) -> String {
    format!("{API}/work?edition={bbid}")
}

pub fn author_url(bbid: &str) -> String {
    format!("{API}/author/{bbid}")
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Alias {
    name: String,
}

/// A work: its name and languages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Work {
    pub bbid: String,
    pub name: String,
    /// ISO 639-1.
    pub language: Option<String>,
}

#[derive(Deserialize)]
struct RawWork {
    bbid: String,
    #[serde(rename = "defaultAlias")]
    default_alias: Option<Alias>,
    #[serde(default)]
    languages: Vec<String>,
}

impl RawWork {
    fn into_work(self) -> Option<Work> {
        let name = self.default_alias?.name.trim().to_string();
        (!name.is_empty()).then(|| Work {
            bbid: self.bbid,
            name,
            language: self.languages.iter().find_map(|l| book::iso639_1(l)),
        })
    }
}

fn json<'a, T: Deserialize<'a>>(body: &'a [u8], what: &str) -> Result<T, String> {
    serde_json::from_slice(body).map_err(|e| format!("bookbrainz {what} json: {e}"))
}

pub fn parse_work(body: &[u8]) -> Result<Option<Work>, String> {
    Ok(json::<RawWork>(body, "work")?.into_work())
}

#[derive(Deserialize)]
struct Related<T> {
    entity: T,
    #[serde(default)]
    relationship: serde_json::Value,
}

impl<T> Related<T> {
    /// The relationship types linking the entity, which the service lists
    /// as an array, or an empty object when there are none.
    fn types(&self) -> Vec<String> {
        self.relationship
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.get("relationshipType")?.as_str())
            .map(str::to_string)
            .collect()
    }
}

/// The work an edition contains; the first when it contains several (an
/// omnibus names the first of its works no better than any).
pub fn parse_works_of_edition(body: &[u8]) -> Result<Option<Work>, String> {
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        works: Vec<Related<RawWork>>,
    }
    let response: Response = json(body, "works")?;
    let mut works = response.works.into_iter();
    Ok(works.next().and_then(|w| w.entity.into_work()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub name: String,
    pub role: &'static str,
    pub bbid: String,
}

/// A work's credited people, by the relationship linking them: a writer is
/// its author.
pub fn parse_authors(body: &[u8]) -> Result<Vec<Person>, String> {
    #[derive(Deserialize)]
    struct RawAuthor {
        bbid: String,
        #[serde(rename = "defaultAlias")]
        default_alias: Option<Alias>,
    }
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        authors: Vec<Related<RawAuthor>>,
    }
    let response: Response = json(body, "authors")?;
    let mut out: Vec<Person> = Vec::new();
    for related in response.authors {
        let types = related.types();
        let Some(name) = related
            .entity
            .default_alias
            .map(|a| a.name.trim().to_string())
            .filter(|n| !n.is_empty())
        else {
            continue;
        };
        for kind in types {
            let role = match kind.as_str() {
                "Writer" | "Author" => Some("Author"),
                other => book::normalize_role(other).filter(|r| *r != "Author"),
            };
            if let Some(role) = role
                && !out.iter().any(|p| p.name == name && p.role == role)
            {
                out.push(Person {
                    name: name.clone(),
                    role,
                    bbid: related.entity.bbid.clone(),
                });
            }
        }
    }
    // Authors first, each kind in BookBrainz's order.
    out.sort_by_key(|p| p.role != "Author");
    Ok(out)
}

/// A series a work is part of, without its place in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub bbid: String,
    pub name: String,
}

/// The series a work is part of.
pub fn parse_series_of_work(body: &[u8]) -> Result<Vec<Series>, String> {
    #[derive(Deserialize)]
    struct RawSeries {
        bbid: String,
        #[serde(rename = "defaultAlias")]
        default_alias: Option<Alias>,
    }
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        series: Vec<Related<RawSeries>>,
    }
    let response: Response = json(body, "series")?;
    Ok(response
        .series
        .into_iter()
        .filter_map(|s| {
            let name = s.entity.default_alias?.name.trim().to_string();
            (!name.is_empty()).then_some(Series {
                bbid: s.entity.bbid,
                name,
            })
        })
        .collect())
}

#[derive(Debug, Deserialize)]
struct Identifier {
    #[serde(rename = "type")]
    kind: String,
    value: String,
}

fn parse_identifiers(body: &[u8]) -> Result<Vec<Identifier>, String> {
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        identifiers: Vec<Identifier>,
    }
    Ok(json::<Response>(body, "identifiers")?.identifiers)
}

/// A work's ids in other catalogues' namespaces, in their value formats.
pub fn parse_work_identifiers(body: &[u8]) -> Result<Vec<(&'static str, String)>, String> {
    let mut out = Vec::new();
    for id in parse_identifiers(body)? {
        let value = id.value.trim().to_string();
        let mapped = match id.kind.as_str() {
            "OpenLibrary Work ID" if value.ends_with('W') => {
                Some(("open-library", format!("works/{value}")))
            }
            "Wikidata Work ID" if value.starts_with('Q') => Some(("wikidata", value)),
            "LibraryThing Work" => Some(("librarything-work", value)),
            _ => None,
        };
        out.extend(mapped);
    }
    Ok(out)
}

/// An edition's ids in other catalogues' namespaces. Its ISBN only when it
/// has exactly one, so the host never pairs the book with another
/// printing's.
pub fn parse_edition_identifiers(body: &[u8]) -> Result<Vec<(&'static str, String)>, String> {
    let mut out = Vec::new();
    let mut isbns: Vec<String> = Vec::new();
    for id in parse_identifiers(body)? {
        let value = id.value.trim().to_string();
        match id.kind.as_str() {
            "ISBN-13" | "ISBN-10" => {
                if let Some(isbn) = book::isbn13(&value)
                    && !isbns.contains(&isbn)
                {
                    isbns.push(isbn);
                }
            }
            "OpenLibrary Book ID" if value.ends_with('M') => {
                out.push(("open-library-edition", format!("books/{value}")));
            }
            _ => {}
        }
    }
    if let [isbn] = isbns.as_slice() {
        out.push(("isbn", isbn.clone()));
    }
    Ok(out)
}

/// One printing: what the edition record itself says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Edition {
    pub bbid: String,
    pub name: String,
    pub authors: Vec<Person>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub page_count: Option<u32>,
    pub release_date: Option<String>,
    pub format: Option<String>,
}

pub fn parse_edition(body: &[u8]) -> Result<Option<Edition>, String> {
    #[derive(Deserialize)]
    struct Credit {
        name: String,
        #[serde(rename = "authorBBID")]
        author_bbid: Option<String>,
    }
    #[derive(Deserialize)]
    struct Credits {
        #[serde(default)]
        names: Vec<Credit>,
    }
    #[derive(Deserialize)]
    struct Publisher {
        name: String,
    }
    #[derive(Deserialize)]
    struct RawEdition {
        bbid: String,
        #[serde(rename = "defaultAlias")]
        default_alias: Option<Alias>,
        #[serde(rename = "authorCredits")]
        author_credits: Option<Credits>,
        #[serde(default)]
        publishers: Vec<Publisher>,
        #[serde(default)]
        languages: Vec<String>,
        pages: Option<u32>,
        #[serde(rename = "releaseEventDate")]
        release_event_date: Option<String>,
        #[serde(rename = "editionFormat")]
        edition_format: Option<String>,
    }
    let raw: RawEdition = json(body, "edition")?;
    let Some(name) = raw
        .default_alias
        .map(|a| a.name.trim().to_string())
        .filter(|n| !n.is_empty())
    else {
        return Ok(None);
    };
    Ok(Some(Edition {
        bbid: raw.bbid,
        name,
        authors: raw
            .author_credits
            .map(|c| c.names)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|c| {
                let name = c.name.trim().to_string();
                (!name.is_empty()).then(|| Person {
                    name,
                    role: "Author",
                    bbid: c.author_bbid.unwrap_or_default(),
                })
            })
            .collect(),
        publisher: raw
            .publishers
            .into_iter()
            .map(|p| p.name.trim().to_string())
            .find(|n| !n.is_empty()),
        language: raw.languages.iter().find_map(|l| book::iso639_1(l)),
        page_count: raw.pages.filter(|p| *p > 0),
        release_date: raw.release_event_date.as_deref().and_then(date),
        format: book::non_empty(raw.edition_format.as_deref()),
    }))
}

/// BookBrainz writes dates with a signed, six-digit year (`+001975-12-19`);
/// as ISO 8601, as precise as given.
pub fn date(raw: &str) -> Option<String> {
    let raw = raw.trim().strip_prefix('+').unwrap_or(raw.trim());
    let mut parts = raw.split('-');
    let year: i32 = parts.next()?.parse().ok().filter(|y| *y > 0)?;
    let mut out = format!("{year:04}");
    for part in parts.take(2) {
        if part.len() != 2 || !part.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        out.push('-');
        out.push_str(part);
    }
    Some(out)
}

/// What an author record says of the person.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AuthorDetails {
    pub name: String,
    pub born: Option<String>,
    pub died: Option<String>,
    pub birthplace: Option<String>,
}

/// An author as a person; a group's dates and area are its founding, not
/// a birth, so they're left out.
pub fn parse_author(body: &[u8]) -> Result<Option<AuthorDetails>, String> {
    #[derive(Deserialize)]
    struct RawAuthor {
        #[serde(rename = "authorType")]
        author_type: Option<String>,
        #[serde(rename = "defaultAlias")]
        default_alias: Option<Alias>,
        #[serde(rename = "beginDate")]
        begin_date: Option<String>,
        #[serde(rename = "endDate")]
        end_date: Option<String>,
        #[serde(rename = "beginArea")]
        begin_area: Option<String>,
    }
    let raw: RawAuthor = json(body, "author")?;
    let Some(name) = raw
        .default_alias
        .map(|a| a.name.trim().to_string())
        .filter(|n| !n.is_empty())
    else {
        return Ok(None);
    };
    let person = raw.author_type.as_deref() != Some("Group");
    Ok(Some(AuthorDetails {
        name,
        born: raw.begin_date.as_deref().and_then(date).filter(|_| person),
        died: raw.end_date.as_deref().and_then(date).filter(|_| person),
        birthplace: book::non_empty(raw.begin_area.as_deref()).filter(|_| person),
    }))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Payload {
    pub title: String,
    pub people: Vec<Person>,
    pub series: Vec<Series>,
    pub ids: Vec<(&'static str, String)>,
    pub original_language: Option<String>,
    pub edition: Option<Edition>,
}

/// The book `work` is, with what was found of it; `edition` when the fetch
/// named one printing.
pub fn payload(
    work: Work,
    people: Vec<Person>,
    series: Vec<Series>,
    work_ids: Vec<(&'static str, String)>,
    edition: Option<(Edition, Vec<(&'static str, String)>)>,
) -> Payload {
    let mut ids = vec![(WORK, work.bbid.clone())];
    ids.extend(work_ids);
    let people = match (people.is_empty(), &edition) {
        // An edition's credits stand in for a work nobody credited.
        (true, Some((edition, _))) => edition.authors.clone(),
        _ => people,
    };
    let edition = edition.map(|(edition, edition_ids)| {
        ids.push((EDITION, edition.bbid.clone()));
        ids.extend(edition_ids);
        edition
    });
    Payload {
        title: work.name,
        people,
        series,
        ids,
        original_language: work.language,
        edition,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK_ID: &str = "f4fc0f56-54b3-45ed-b4a6-a204760ff524";
    const EDITION_ID: &str = "eebe3fd3-abd2-4fb8-b040-4f47bf0b164b";
    const WORK_BODY: &[u8] =
        include_bytes!("../fixtures/work_f4fc0f56-54b3-45ed-b4a6-a204760ff524.json");
    const AUTHORS: &[u8] =
        include_bytes!("../fixtures/authors_of_f4fc0f56-54b3-45ed-b4a6-a204760ff524.json");
    const SERIES_OF: &[u8] =
        include_bytes!("../fixtures/series_of_f4fc0f56-54b3-45ed-b4a6-a204760ff524.json");
    const WORK_IDS: &[u8] =
        include_bytes!("../fixtures/work_identifiers_f4fc0f56-54b3-45ed-b4a6-a204760ff524.json");
    const EDITION_BODY: &[u8] =
        include_bytes!("../fixtures/edition_eebe3fd3-abd2-4fb8-b040-4f47bf0b164b.json");
    const EDITION_IDS: &[u8] =
        include_bytes!("../fixtures/edition_identifiers_eebe3fd3-abd2-4fb8-b040-4f47bf0b164b.json");
    const WORKS_OF: &[u8] =
        include_bytes!("../fixtures/works_of_eebe3fd3-abd2-4fb8-b040-4f47bf0b164b.json");
    const AUTHOR: &[u8] =
        include_bytes!("../fixtures/author_272a2e3c-159a-4469-a62a-b8fabb0380e4.json");

    #[test]
    fn urls_and_ids() {
        assert_eq!(
            work_url(WORK_ID),
            format!("https://api.bookbrainz.org/1/work/{WORK_ID}")
        );
        assert_eq!(
            series_of_work_url(WORK_ID),
            format!("https://api.bookbrainz.org/1/series?work={WORK_ID}")
        );
        assert_eq!(
            bbid(&WORK_ID.to_ascii_uppercase()).as_deref(),
            Some(WORK_ID)
        );
        assert_eq!(bbid("../work/x"), None);
    }

    #[test]
    fn a_work_with_its_author_unnumbered_series_and_cross_ids() {
        let work = parse_work(WORK_BODY).unwrap().unwrap();
        assert_eq!(work.name, "The Way of Kings");
        assert_eq!(work.language.as_deref(), Some("en"));
        let people = parse_authors(AUTHORS).unwrap();
        assert_eq!(
            people,
            [Person {
                name: "Brandon Sanderson".into(),
                role: "Author",
                bbid: "272a2e3c-159a-4469-a62a-b8fabb0380e4".into(),
            }]
        );
        let series = parse_series_of_work(SERIES_OF).unwrap();
        assert_eq!(
            series,
            [Series {
                bbid: "fd1b8b9f-7b13-4b02-89bd-3627fc3f2787".into(),
                name: "The Stormlight Archive".into(),
            }]
        );
        let ids = parse_work_identifiers(WORK_IDS).unwrap();
        assert_eq!(
            ids,
            [
                ("open-library", "works/OL15358691W".to_string()),
                ("librarything-work", "8556314".to_string()),
                ("wikidata", "Q2136877".to_string()),
            ]
        );
        let p = payload(work, people, series, ids, None);
        assert_eq!(p.title, "The Way of Kings");
        assert_eq!(p.ids[0], (WORK, WORK_ID.to_string()));
        assert_eq!(p.series[0].name, "The Stormlight Archive");
        assert!(p.edition.is_none());
    }

    #[test]
    fn an_edition_leads_to_its_work_and_carries_its_isbn() {
        let edition = parse_edition(EDITION_BODY).unwrap().unwrap();
        assert_eq!(edition.name, "Harry Potter and the Deathly Hallows");
        assert_eq!(edition.publisher.as_deref(), Some("Bloomsbury"));
        assert_eq!(edition.language.as_deref(), Some("en"));
        assert_eq!(edition.page_count, None);
        assert_eq!(edition.release_date, None);
        assert_eq!(edition.authors[0].name, "J. K. Rowling");
        let ids = parse_edition_identifiers(EDITION_IDS).unwrap();
        assert_eq!(ids, [("isbn", "9781408812792".to_string())]);
        let work = parse_works_of_edition(WORKS_OF).unwrap().unwrap();
        assert_eq!(work.bbid, "0460018a-ad33-4b95-9951-1cce1a9a441b");
        let p = payload(
            work,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Some((edition, ids)),
        );
        assert_eq!(p.people[0].name, "J. K. Rowling", "the edition's credit");
        assert!(p.ids.contains(&(EDITION, EDITION_ID.to_string())));
        assert!(p.ids.contains(&("isbn", "9781408812792".to_string())));
    }

    #[test]
    fn two_isbns_name_no_one_printing() {
        let body = br#"{"identifiers":[{"type":"ISBN-13","value":"9780765326355"},{"type":"ISBN-10","value":"0593135202"}]}"#;
        assert!(parse_edition_identifiers(body).unwrap().is_empty());
        let same = br#"{"identifiers":[{"type":"ISBN-13","value":"978-0-593-13520-4"},{"type":"ISBN-10","value":"0593135202"},{"type":"OpenLibrary Book ID","value":"OL1M"}]}"#;
        assert_eq!(
            parse_edition_identifiers(same).unwrap(),
            [
                ("open-library-edition", "books/OL1M".to_string()),
                ("isbn", "9780593135204".to_string()),
            ]
        );
    }

    #[test]
    fn roles_beyond_writing() {
        let body = br#"{"authors":[
            {"entity":{"bbid":"a","defaultAlias":{"name":"Writer One"}},"relationship":[{"relationshipType":"Writer"}]},
            {"entity":{"bbid":"b","defaultAlias":{"name":"Trans Lator"}},"relationship":[{"relationshipType":"Translator"}]},
            {"entity":{"bbid":"c","defaultAlias":{"name":"Some Body"}},"relationship":{}}
        ]}"#;
        let people = parse_authors(body).unwrap();
        assert_eq!(
            people
                .iter()
                .map(|p| (p.name.as_str(), p.role))
                .collect::<Vec<_>>(),
            [("Writer One", "Author"), ("Trans Lator", "Translator")]
        );
    }

    #[test]
    fn people_and_dates() {
        let author = parse_author(AUTHOR).unwrap().unwrap();
        assert_eq!(author.name, "Brandon Sanderson");
        assert_eq!(author.born.as_deref(), Some("1975-12-19"));
        assert_eq!(author.birthplace.as_deref(), Some("Lincoln"));
        assert_eq!(date("+002007-07").as_deref(), Some("2007-07"));
        assert_eq!(date(""), None);
        let group = br#"{"authorType":"Group","defaultAlias":{"name":"Collective"},"beginDate":"+001990","beginArea":"Paris"}"#;
        let group = parse_author(group).unwrap().unwrap();
        assert_eq!((group.born, group.birthplace), (None, None));
    }
}
