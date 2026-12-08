// SPDX-License-Identifier: AGPL-3.0-only
//
// Wikidata's Action API: request URLs and response parsing, pure so it is
// testable off-target against recorded fixtures.
//
// A book is found by a statement it carries (an ISBN, another catalogue's
// id) through the search index's `haswbstatement`, then read with
// `wbgetentities`. An ISBN usually names an edition item, whose "edition
// of" (P629) leads to the work; series, authors and cross-ids live on the
// work.

use std::collections::HashMap;

use serde::Deserialize;

use crate::book;

pub const API: &str = "https://www.wikidata.org/w/api.php";
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";
/// Seconds of replication lag past which Wikidata asks bots to wait.
const MAX_LAG: u32 = 5;
/// `wbgetentities` takes at most 50 ids.
pub const MAX_IDS: usize = 50;

pub const WIKIDATA: &str = "wikidata";

/// Properties read here, by what they say.
pub mod prop {
    pub const INSTANCE_OF: &str = "P31";
    pub const EDITION_OF: &str = "P629";
    pub const AUTHOR: &str = "P50";
    pub const SERIES: &str = "P179";
    pub const SERIES_ORDINAL: &str = "P1545";
    pub const GENRE: &str = "P136";
    pub const PUBLISHED: &str = "P577";
    pub const LANGUAGE: &str = "P407";
    pub const TITLE: &str = "P1476";
    pub const PUBLISHER: &str = "P123";
    pub const PAGES: &str = "P1104";
    pub const ISBN13: &str = "P212";
    pub const ISBN10: &str = "P957";
    pub const OPEN_LIBRARY: &str = "P648";
    pub const GOODREADS_WORK: &str = "P8383";
    pub const GOODREADS_EDITION: &str = "P2969";
    pub const LIBRARYTHING_WORK: &str = "P1085";
    pub const ISFDB_TITLE: &str = "P1274";
    pub const BOOKBRAINZ_WORK: &str = "P7823";
    pub const BOOKBRAINZ_EDITION: &str = "P12351";
    pub const GOOGLE_BOOKS: &str = "P675";
    pub const BORN: &str = "P569";
    pub const DIED: &str = "P570";
    pub const BIRTHPLACE: &str = "P19";
}

/// The properties an [`Entity`] keeps; the rest of an item (often hundreds
/// of statements for a person) is dropped as it's parsed.
const KEPT: &[&str] = &[
    prop::INSTANCE_OF,
    prop::EDITION_OF,
    prop::AUTHOR,
    prop::SERIES,
    prop::GENRE,
    prop::PUBLISHED,
    prop::LANGUAGE,
    prop::TITLE,
    prop::PUBLISHER,
    prop::PAGES,
    prop::ISBN13,
    prop::ISBN10,
    prop::OPEN_LIBRARY,
    prop::GOODREADS_WORK,
    prop::GOODREADS_EDITION,
    prop::LIBRARYTHING_WORK,
    prop::ISFDB_TITLE,
    prop::BOOKBRAINZ_WORK,
    prop::BOOKBRAINZ_EDITION,
    prop::GOOGLE_BOOKS,
    prop::BORN,
    prop::DIED,
    prop::BIRTHPLACE,
];

pub fn headers() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/json".into()),
        ("user-agent".into(), USER_AGENT.into()),
    ]
}

/// An item id (`Q42`), or `None` for anything else.
pub fn qid(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let digits = raw.strip_prefix('Q').or_else(|| raw.strip_prefix('q'))?;
    (!digits.is_empty() && digits.len() <= 12 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("Q{digits}"))
}

/// The statements that find an item by one of another catalogue's ids, in
/// `haswbstatement` form, or `None` for an id Wikidata doesn't carry.
/// Wikidata writes ISBNs hyphenated where their ranges split them, so an
/// ISBN is asked as every way its digits could split.
pub fn statements_for(namespace: &str, value: &str) -> Option<Vec<String>> {
    let value = value.trim();
    let plain = |property: &str, value: &str| {
        let ok = !value.is_empty()
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'));
        ok.then(|| vec![format!("{property}={value}")])
    };
    match namespace {
        "isbn" => book::isbn13(value).map(|isbn| isbn_statements(&isbn)),
        "open-library" => plain(prop::OPEN_LIBRARY, value.strip_prefix("works/")?),
        "open-library-edition" => plain(prop::OPEN_LIBRARY, value.strip_prefix("books/")?),
        "goodreads-work" => plain(prop::GOODREADS_WORK, value),
        "goodreads-edition" => plain(prop::GOODREADS_EDITION, value),
        "librarything-work" => plain(prop::LIBRARYTHING_WORK, value),
        "isfdb-title" => plain(prop::ISFDB_TITLE, value),
        "bookbrainz-work" => plain(prop::BOOKBRAINZ_WORK, value),
        "bookbrainz-edition" => plain(prop::BOOKBRAINZ_EDITION, value),
        "googlebooks" => plain(prop::GOOGLE_BOOKS, value),
        _ => None,
    }
}

/// Every hyphenation of an ISBN-13 as an ISBN-13 (P212) statement, and of
/// its ISBN-10 (P957) when it has one. Registration groups run one to five
/// digits and registrants one to seven, which is 25 splits each.
fn isbn_statements(isbn13: &str) -> Vec<String> {
    let (prefix, body, check) = (&isbn13[..3], &isbn13[3..12], &isbn13[12..]);
    let mut out = hyphenations(body)
        .map(|split| format!("{}={prefix}-{split}-{check}", prop::ISBN13))
        .collect::<Vec<_>>();
    if prefix == "978" {
        let check10 = isbn10_check(body);
        out.extend(hyphenations(body).map(|split| format!("{}={split}-{check10}", prop::ISBN10)));
    }
    out
}

fn hyphenations(digits: &str) -> impl Iterator<Item = String> + '_ {
    (1..=5).flat_map(move |group| {
        (1..=7)
            .filter(move |registrant| group + registrant < digits.len())
            .map(move |registrant| {
                let (g, rest) = digits.split_at(group);
                let (r, p) = rest.split_at(registrant);
                format!("{g}-{r}-{p}")
            })
    })
}

fn isbn10_check(nine: &str) -> char {
    let sum: u32 = nine
        .bytes()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * (10 - i as u32))
        .sum();
    match (11 - sum % 11) % 11 {
        10 => 'X',
        d => char::from(b'0' + d as u8),
    }
}

fn base() -> String {
    format!("{API}?format=json&maxlag={MAX_LAG}")
}

/// A search for items carrying any of `statements`.
pub fn search_url(statements: &[String]) -> String {
    let query = format!("haswbstatement:{}", statements.join("|"));
    format!(
        "{}&action=query&list=search&srlimit=5&srprop=&srsearch={}",
        base(),
        book::percent_encode(&query)
    )
}

/// Items `ids`, with their statements unless `labels_only`. Labels are asked
/// in English and Wikidata's language-neutral `mul`.
pub fn entities_url(ids: &[String], labels_only: bool) -> String {
    let props = if labels_only {
        "labels"
    } else {
        "labels%7Cclaims"
    };
    format!(
        "{}&action=wbgetentities&props={props}&languages=en%7Cmul&ids={}",
        base(),
        ids.join("%7C")
    )
}

/// What an Action API error says to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// Replicas are lagging; try again later.
    Lagged,
    /// No such item.
    Missing,
    Other(String),
}

#[derive(Deserialize)]
struct ErrorBody {
    code: String,
    #[serde(default)]
    info: String,
}

fn api_error(error: ErrorBody) -> ApiError {
    match error.code.as_str() {
        "maxlag" => ApiError::Lagged,
        "no-such-entity" => ApiError::Missing,
        _ => ApiError::Other(format!("wikidata {}: {}", error.code, error.info)),
    }
}

/// The items a search found, best first.
pub fn parse_search(body: &[u8]) -> Result<Vec<String>, ApiError> {
    #[derive(Deserialize)]
    struct Hit {
        title: String,
    }
    #[derive(Deserialize)]
    struct Query {
        #[serde(default)]
        search: Vec<Hit>,
    }
    #[derive(Deserialize)]
    struct Response {
        query: Option<Query>,
        error: Option<ErrorBody>,
    }
    let response: Response = serde_json::from_slice(body)
        .map_err(|e| ApiError::Other(format!("wikidata search json: {e}")))?;
    if let Some(error) = response.error {
        return Err(api_error(error));
    }
    Ok(response
        .query
        .map(|q| q.search)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|hit| qid(&hit.title))
        .collect())
}

/// One statement's value, as far as this plugin reads them.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Item(String),
    Text(String),
    /// An ISO 8601 date as precise as the statement is: `YYYY`, `YYYY-MM`
    /// or `YYYY-MM-DD`.
    Date(String),
    Quantity(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub value: Value,
    /// The series ordinal (P1545) qualifying it, for a series statement.
    pub ordinal: Option<String>,
}

/// An item, with its English (else `mul`) label and the statements of the
/// [`KEPT`] properties, preferred ones first and deprecated ones dropped.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entity {
    pub id: String,
    pub label: Option<String>,
    pub claims: HashMap<String, Vec<Statement>>,
}

impl Entity {
    pub fn values(&self, property: &str) -> impl Iterator<Item = &Value> {
        self.claims
            .get(property)
            .into_iter()
            .flatten()
            .map(|s| &s.value)
    }

    pub fn items(&self, property: &str) -> Vec<String> {
        self.values(property)
            .filter_map(|v| match v {
                Value::Item(id) => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn texts(&self, property: &str) -> Vec<String> {
        self.values(property)
            .filter_map(|v| match v {
                Value::Text(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn date(&self, property: &str) -> Option<String> {
        self.values(property).find_map(|v| match v {
            Value::Date(d) => Some(d.clone()),
            _ => None,
        })
    }

    /// Whether this item is one printing or recording of a work rather than
    /// the work: it says which work it's an edition of.
    pub fn is_edition(&self) -> bool {
        !self.items(prop::EDITION_OF).is_empty()
    }
}

#[derive(Deserialize)]
struct RawLabel {
    value: String,
}

#[derive(Deserialize)]
struct RawSnak {
    #[serde(default)]
    datavalue: Option<RawValue>,
}

#[derive(Deserialize)]
struct RawValue {
    #[serde(rename = "type")]
    kind: String,
    value: serde_json::Value,
}

#[derive(Deserialize)]
struct RawClaim {
    mainsnak: RawSnak,
    #[serde(default)]
    rank: String,
    #[serde(default)]
    qualifiers: HashMap<String, Vec<RawSnak>>,
}

#[derive(Deserialize)]
struct RawEntity {
    id: Option<String>,
    #[serde(default)]
    missing: Option<serde_json::Value>,
    #[serde(default)]
    labels: HashMap<String, RawLabel>,
    #[serde(default)]
    claims: HashMap<String, Vec<RawClaim>>,
}

fn value(raw: &RawValue) -> Option<Value> {
    match raw.kind.as_str() {
        "wikibase-entityid" => raw
            .value
            .get("id")
            .and_then(serde_json::Value::as_str)
            .and_then(qid)
            .map(Value::Item),
        "string" => raw
            .value
            .as_str()
            .map(|s| Value::Text(s.trim().to_string())),
        "monolingualtext" => raw
            .value
            .get("text")
            .and_then(serde_json::Value::as_str)
            .map(|s| Value::Text(s.trim().to_string())),
        "time" => {
            let time = raw.value.get("time")?.as_str()?;
            let precision = raw.value.get("precision")?.as_u64()?;
            date(time, precision).map(Value::Date)
        }
        "quantity" => raw
            .value
            .get("amount")
            .and_then(serde_json::Value::as_str)
            .and_then(|a| a.trim_start_matches('+').parse().ok())
            .map(Value::Quantity),
        _ => None,
    }
}

/// A Wikidata time (`+2010-08-31T00:00:00Z`) at its precision (9 a year,
/// 10 a month, 11 a day) as ISO 8601. Coarser times and years before the
/// common era name no date a book was published on.
fn date(time: &str, precision: u64) -> Option<String> {
    let time = time.strip_prefix('+')?;
    let (year, rest) = time.split_once('-')?;
    let year: i32 = year.parse().ok().filter(|y| *y > 0)?;
    let month = rest.get(..2)?;
    let day = rest.get(3..5)?;
    match precision {
        9 => Some(format!("{year:04}")),
        10 => Some(format!("{year:04}-{month}")),
        11.. => Some(format!("{year:04}-{month}-{day}")),
        _ => None,
    }
}

fn entity(raw: RawEntity) -> Option<Entity> {
    if raw.missing.is_some() {
        return None;
    }
    let id = raw.id.as_deref().and_then(qid)?;
    let label = ["en", "mul"]
        .iter()
        .find_map(|lang| raw.labels.get(*lang))
        .or_else(|| raw.labels.values().next())
        .map(|l| l.value.trim().to_string())
        .filter(|l| !l.is_empty());
    let mut claims = HashMap::new();
    for (property, raw_claims) in raw.claims {
        if !KEPT.contains(&property.as_str()) {
            continue;
        }
        let mut statements: Vec<(bool, Statement)> = raw_claims
            .iter()
            .filter(|c| c.rank != "deprecated")
            .filter_map(|c| {
                let value = value(c.mainsnak.datavalue.as_ref()?)?;
                let ordinal = c
                    .qualifiers
                    .get(prop::SERIES_ORDINAL)
                    .into_iter()
                    .flatten()
                    .find_map(|q| match value_of(q)? {
                        Value::Text(s) => Some(s),
                        _ => None,
                    });
                Some((c.rank == "preferred", Statement { value, ordinal }))
            })
            .collect();
        // Stable, so statements of one rank keep Wikidata's order.
        statements.sort_by_key(|(preferred, _)| !preferred);
        claims.insert(
            property,
            statements.into_iter().map(|(_, s)| s).collect::<Vec<_>>(),
        );
    }
    Some(Entity { id, label, claims })
}

fn value_of(snak: &RawSnak) -> Option<Value> {
    value(snak.datavalue.as_ref()?)
}

/// The items a `wbgetentities` answer carries, by id; missing ones are left
/// out.
pub fn parse_entities(body: &[u8]) -> Result<HashMap<String, Entity>, ApiError> {
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        entities: HashMap<String, RawEntity>,
        error: Option<ErrorBody>,
    }
    let response: Response = serde_json::from_slice(body)
        .map_err(|e| ApiError::Other(format!("wikidata entities json: {e}")))?;
    if let Some(error) = response.error {
        return Err(api_error(error));
    }
    Ok(response
        .entities
        .into_values()
        .filter_map(entity)
        .map(|e| (e.id.clone(), e))
        .collect())
}

/// ISO 639-1 for the language items books are most often in. Reading a
/// language's own code (P218) would cost a request per language.
pub fn language_code(item: &str) -> Option<&'static str> {
    Some(match item {
        "Q1860" => "en",
        "Q150" => "fr",
        "Q188" => "de",
        "Q1321" => "es",
        "Q652" => "it",
        "Q5146" => "pt",
        "Q7737" => "ru",
        "Q5287" => "ja",
        "Q7850" => "zh",
        "Q9176" => "ko",
        "Q7411" => "nl",
        "Q9027" => "sv",
        "Q9035" => "da",
        "Q25167" => "nb",
        "Q9043" => "no",
        "Q1412" => "fi",
        "Q809" => "pl",
        "Q9056" => "cs",
        "Q9067" => "hu",
        "Q256" => "tr",
        "Q13955" => "ar",
        "Q9288" => "he",
        "Q1568" => "hi",
        "Q9129" => "el",
        "Q7913" => "ro",
        "Q8798" => "uk",
        "Q397" => "la",
        "Q7026" => "ca",
        _ => return None,
    })
}

/// The ids, beside the item's own, a work carries in other catalogues'
/// namespaces, in their value formats. Not MusicBrainz's release groups
/// (P436): on a book's item they name a reading, a soundtrack or a concept
/// album, never the book a file holds.
fn work_ids(work: &Entity) -> Vec<(&'static str, String)> {
    let mut out = vec![(WIKIDATA, work.id.clone())];
    for value in work.texts(prop::OPEN_LIBRARY) {
        if value.ends_with('W') {
            out.push(("open-library", format!("works/{value}")));
        }
    }
    for (property, namespace) in [
        (prop::GOODREADS_WORK, "goodreads-work"),
        (prop::LIBRARYTHING_WORK, "librarything-work"),
        (prop::ISFDB_TITLE, "isfdb-title"),
        (prop::BOOKBRAINZ_WORK, "bookbrainz-work"),
    ] {
        for value in work.texts(property) {
            out.push((namespace, value));
        }
    }
    out
}

/// An edition's ids in other catalogues. Its ISBN only when it has exactly
/// one, so the host never pairs the book with another printing's.
fn edition_ids(edition: &Entity) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let isbns: Vec<String> = edition
        .texts(prop::ISBN13)
        .iter()
        .chain(&edition.texts(prop::ISBN10))
        .filter_map(|i| book::isbn13(i))
        .fold(Vec::new(), |mut acc, isbn| {
            if !acc.contains(&isbn) {
                acc.push(isbn);
            }
            acc
        });
    if let [isbn] = isbns.as_slice() {
        out.push(("isbn", isbn.clone()));
    }
    for value in edition.texts(prop::OPEN_LIBRARY) {
        if value.ends_with('M') {
            out.push(("open-library-edition", format!("books/{value}")));
        }
    }
    for (property, namespace) in [
        (prop::GOODREADS_EDITION, "goodreads-edition"),
        (prop::GOOGLE_BOOKS, "googlebooks"),
        (prop::BOOKBRAINZ_EDITION, "bookbrainz-edition"),
    ] {
        for value in edition.texts(property) {
            out.push((namespace, value));
        }
    }
    out
}

/// The items whose labels a payload names: authors, series, genres and the
/// edition's publisher.
pub fn labels_wanted(work: &Entity, edition: Option<&Entity>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let from_edition = edition
        .map(|e| [e.items(prop::AUTHOR), e.items(prop::PUBLISHER)].concat())
        .unwrap_or_default();
    for id in work
        .items(prop::AUTHOR)
        .into_iter()
        .chain(work.items(prop::SERIES))
        .chain(work.items(prop::GENRE))
        .chain(from_edition)
    {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out.truncate(MAX_IDS);
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub position: Option<String>,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub name: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Payload {
    pub title: String,
    pub year: Option<i32>,
    /// When the work was first published.
    pub first_published: Option<String>,
    /// When the edition the fetch named was.
    pub release_date: Option<String>,
    pub original_language: Option<String>,
    pub authors: Vec<Person>,
    pub series: Vec<Series>,
    pub genres: Vec<String>,
    pub ids: Vec<(&'static str, String)>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub page_count: Option<u32>,
}

/// What `work` (and `edition`, when the fetch named one) say of the book,
/// with `labels` naming the items they refer to. `None` for a work without
/// a title.
pub fn payload(
    work: &Entity,
    edition: Option<&Entity>,
    labels: &HashMap<String, String>,
) -> Option<Payload> {
    let label = |id: &str| labels.get(id).cloned();
    let title = work
        .label
        .clone()
        .or_else(|| work.texts(prop::TITLE).into_iter().next())
        .or_else(|| edition.and_then(|e| e.label.clone()))?;
    let mut authors: Vec<Person> = Vec::new();
    let author_items = match work.items(prop::AUTHOR) {
        items if items.is_empty() => edition.map(|e| e.items(prop::AUTHOR)).unwrap_or_default(),
        items => items,
    };
    for id in author_items {
        if let Some(name) = label(&id)
            && !authors.iter().any(|a| a.id == id)
        {
            authors.push(Person { name, id });
        }
    }
    let mut series: Vec<Series> = work
        .claims
        .get(prop::SERIES)
        .into_iter()
        .flatten()
        .filter_map(|s| match &s.value {
            Value::Item(id) => Some(Series {
                name: label(id)?,
                position: s.ordinal.as_deref().and_then(book::series_position),
                id: id.clone(),
            }),
            _ => None,
        })
        .collect();
    // A numbered series says more than the universe a book is set in.
    series.sort_by_key(|s| s.position.is_none());
    let genres = work
        .items(prop::GENRE)
        .iter()
        .filter_map(|id| label(id))
        .map(|g| capitalized(&g))
        .fold(Vec::new(), |mut acc: Vec<String>, g| {
            if !acc.contains(&g) {
                acc.push(g);
            }
            acc
        });
    let first_published = work.date(prop::PUBLISHED);
    let language_of = |e: &Entity| {
        e.items(prop::LANGUAGE)
            .iter()
            .find_map(|l| language_code(l))
            .map(str::to_string)
    };
    let mut ids = work_ids(work);
    if let Some(edition) = edition {
        ids.extend(edition_ids(edition));
    }
    Some(Payload {
        title,
        year: first_published.as_deref().and_then(book::year_of),
        release_date: edition.and_then(|e| e.date(prop::PUBLISHED)),
        first_published,
        original_language: language_of(work),
        authors,
        series,
        genres,
        ids,
        language: edition.and_then(language_of),
        publisher: edition
            .and_then(|e| e.items(prop::PUBLISHER).into_iter().next())
            .and_then(|id| label(&id)),
        page_count: edition.and_then(|e| {
            e.values(prop::PAGES).find_map(|v| match v {
                Value::Quantity(n) if *n >= 1.0 && *n < 100_000.0 => Some(*n as u32),
                _ => None,
            })
        }),
    })
}

/// Wikidata labels genres in lower case ("high fantasy"); other providers
/// capitalize them.
fn capitalized(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Labels by item id, from a labels-only `wbgetentities` answer.
pub fn labels(entities: &HashMap<String, Entity>) -> HashMap<String, String> {
    entities
        .iter()
        .filter_map(|(id, e)| Some((id.clone(), e.label.clone()?)))
        .collect()
}

/// What a person's item says of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PersonDetails {
    pub name: Option<String>,
    pub born: Option<String>,
    pub died: Option<String>,
    /// The item naming where they were born, for its label.
    pub birthplace: Option<String>,
}

pub fn person(entity: &Entity) -> PersonDetails {
    PersonDetails {
        name: entity.label.clone(),
        born: entity.date(prop::BORN),
        died: entity.date(prop::DIED),
        birthplace: entity.items(prop::BIRTHPLACE).into_iter().next(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &[u8] = include_bytes!("../fixtures/search_isbn_9780765326355.json");
    const EDITION: &[u8] = include_bytes!("../fixtures/entity_Q126707688.json");
    const WORK: &[u8] = include_bytes!("../fixtures/entity_Q2136877.json");
    const LABELS: &[u8] = include_bytes!("../fixtures/labels_way_of_kings.json");
    const PERSON: &[u8] = include_bytes!("../fixtures/entity_Q457608.json");
    const MISSING: &[u8] = include_bytes!("../fixtures/missing_entity.json");

    fn one(body: &[u8], id: &str) -> Entity {
        parse_entities(body).unwrap().remove(id).unwrap()
    }

    #[test]
    fn an_isbn_is_asked_in_every_hyphenation_wikidata_might_store() {
        let statements = statements_for("isbn", "9780765326355").unwrap();
        assert_eq!(statements.len(), 50);
        assert!(statements.contains(&"P212=978-0-7653-2635-5".to_string()));
        assert!(statements.contains(&"P957=0-7653-2635-3".to_string()));
        let no_isbn10 = statements_for("isbn", "9791032305690").unwrap();
        assert_eq!(no_isbn10.len(), 25, "979 ISBNs have no ISBN-10");
        assert_eq!(isbn10_check("080442957"), 'X');
        assert_eq!(statements_for("isbn", "not an isbn"), None);
    }

    #[test]
    fn other_catalogues_ids_map_to_their_properties() {
        assert_eq!(
            statements_for("open-library", "works/OL15358691W"),
            Some(vec!["P648=OL15358691W".into()])
        );
        assert_eq!(statements_for("open-library", "authors/OL1A"), None);
        assert_eq!(
            statements_for("bookbrainz-work", "f4fc0f56-54b3-45ed-b4a6-a204760ff524"),
            Some(vec!["P7823=f4fc0f56-54b3-45ed-b4a6-a204760ff524".into()])
        );
        assert_eq!(statements_for("isfdb-title", "1139069 OR x"), None);
        assert_eq!(statements_for("tmdb", "603"), None);
        assert_eq!(qid("q42").as_deref(), Some("Q42"));
        assert_eq!(qid("P42"), None);
    }

    #[test]
    fn urls_ask_for_lag_aware_json() {
        let url = search_url(&["P648=OL1W".into(), "P648=OL2W".into()]);
        assert_eq!(
            url,
            "https://www.wikidata.org/w/api.php?format=json&maxlag=5&action=query&list=search&srlimit=5&srprop=&srsearch=haswbstatement%3AP648%3DOL1W%7CP648%3DOL2W"
        );
        assert_eq!(
            entities_url(&["Q1".into(), "Q2".into()], true),
            "https://www.wikidata.org/w/api.php?format=json&maxlag=5&action=wbgetentities&props=labels&languages=en%7Cmul&ids=Q1%7CQ2"
        );
    }

    #[test]
    fn search_hits_and_errors() {
        assert_eq!(parse_search(SEARCH).unwrap(), ["Q126707688"]);
        let lagged = br#"{"error":{"code":"maxlag","info":"Waiting: 6 seconds lagged."}}"#;
        assert_eq!(parse_search(lagged), Err(ApiError::Lagged));
        assert_eq!(parse_entities(MISSING), Err(ApiError::Missing));
    }

    #[test]
    fn an_isbns_edition_leads_to_its_work_with_series_and_cross_ids() {
        let edition = one(EDITION, "Q126707688");
        assert!(edition.is_edition());
        assert_eq!(edition.items(prop::EDITION_OF), ["Q2136877"]);
        let work = one(WORK, "Q2136877");
        assert!(!work.is_edition());
        let wanted = labels_wanted(&work, Some(&edition));
        assert_eq!(
            wanted,
            ["Q457608", "Q7766706", "Q326439", "Q132311", "Q8253"]
        );
        let labels = labels(&parse_entities(LABELS).unwrap());
        let p = payload(&work, Some(&edition), &labels).unwrap();
        assert_eq!(p.title, "The Way of Kings");
        assert_eq!(p.first_published.as_deref(), Some("2010-08-31"));
        assert_eq!(p.year, Some(2010));
        assert_eq!(p.release_date.as_deref(), Some("2010"));
        assert_eq!(
            p.authors,
            [Person {
                name: "Brandon Sanderson".into(),
                id: "Q457608".into()
            }]
        );
        assert_eq!(
            p.series,
            [Series {
                name: "The Stormlight Archive".into(),
                position: Some("1".into()),
                id: "Q7766706".into(),
            }]
        );
        assert_eq!(p.genres, ["High fantasy", "Fantasy", "Fiction"]);
        assert_eq!(p.original_language.as_deref(), Some("en"));
        assert_eq!(p.language.as_deref(), Some("en"));
        assert_eq!(p.page_count, Some(1007));
        for id in [
            ("wikidata", "Q2136877"),
            ("open-library", "works/OL15358691W"),
            ("goodreads-work", "8134945"),
            ("librarything-work", "8556314"),
            ("isfdb-title", "1139069"),
            ("bookbrainz-work", "f4fc0f56-54b3-45ed-b4a6-a204760ff524"),
            ("isbn", "9780765326355"),
            ("open-library-edition", "books/OL25883754M"),
            ("goodreads-edition", "7235533"),
        ] {
            assert!(
                p.ids.contains(&(id.0, id.1.to_string())),
                "{id:?} in {:?}",
                p.ids
            );
        }
    }

    #[test]
    fn a_work_alone_names_no_edition_ids() {
        let work = one(WORK, "Q2136877");
        let p = payload(&work, None, &HashMap::new()).unwrap();
        assert!(p.ids.iter().all(|(ns, _)| !matches!(
            *ns,
            "isbn" | "open-library-edition" | "goodreads-edition" | "googlebooks"
        )));
        assert_eq!(p.release_date, None);
        assert!(p.series.is_empty(), "an unlabelled series is skipped");
    }

    #[test]
    fn dates_keep_their_precision() {
        assert_eq!(
            date("+2010-08-31T00:00:00Z", 11).as_deref(),
            Some("2010-08-31")
        );
        assert_eq!(
            date("+2010-08-00T00:00:00Z", 10).as_deref(),
            Some("2010-08")
        );
        assert_eq!(date("+2010-00-00T00:00:00Z", 9).as_deref(), Some("2010"));
        assert_eq!(date("+2000-00-00T00:00:00Z", 7), None, "a century");
        assert_eq!(date("-0500-00-00T00:00:00Z", 9), None);
    }

    #[test]
    fn a_person_has_dates_and_a_birthplace() {
        let p = person(&one(PERSON, "Q457608"));
        assert_eq!(p.name.as_deref(), Some("Brandon Sanderson"));
        assert_eq!(p.born.as_deref(), Some("1975-12-19"));
        assert_eq!(p.died, None);
        assert!(p.birthplace.is_some());
    }
}
