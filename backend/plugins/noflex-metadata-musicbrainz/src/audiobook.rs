// SPDX-License-Identifier: AGPL-3.0-only
//
// Audiobooks in MusicBrainz: release groups whose secondary types say
// Audiobook or Audio drama. Each narration is a release group of its own,
// credited "Author read by Narrator", with releases (CD, cassette, digital)
// that split the reading into tracks differently. Only a release says how
// long its tracks are, so chapters come from one release: the one a search
// found by the file's ASIN or ISBN, or the group's only one. The host
// applies them only to a recording of the same length.

use serde::Deserialize;

use crate::{
    api::API_BASE,
    book::{self, Evidence, Hints},
};

/// Secondary types that make a release group a book rather than music.
const BOOK_TYPES: [&str; 2] = ["Audiobook", "Audio drama"];
/// What an artist credit's join phrase says before a narrator.
const NARRATED: [&str; 8] = [
    "read by",
    "narrated by",
    "performed by",
    "lu par",
    "gelesen von",
    "leído por",
    "letto da",
    "voorgelezen door",
];
const MAX_GENRES: usize = 10;

/// The id namespace of a release: one pressing or download of a reading.
pub const RELEASE_NAMESPACE: &str = "musicbrainz-release";
/// The id namespace of a series of release groups.
pub const SERIES_NAMESPACE: &str = "musicbrainz-series";

/// Release groups that may be audiobooks titled `title`.
pub fn search_url(title: &str) -> String {
    let escaped = title.replace(['\\', '"'], " ");
    let query = format!(
        "releasegroup:\"{}\" AND (secondarytype:audiobook OR secondarytype:\"audio drama\")",
        escaped.trim()
    );
    format!(
        "{API_BASE}/release-group/?query={}&fmt=json&limit=25",
        book::percent_encode(&query)
    )
}

/// Releases carrying `asin`, or `barcode` (a book's ISBN).
pub fn release_search_url(field: &str, value: &str) -> String {
    let query = format!("{field}:{value}");
    format!(
        "{API_BASE}/release/?query={}&fmt=json&limit=5",
        book::percent_encode(&query)
    )
}

/// A release group with its series, beyond what the album lookup reads.
pub fn group_url(id: &str) -> String {
    format!(
        "{API_BASE}/release-group/{id}?fmt=json&inc=artist-credits+genres+releases+ratings+series-rels"
    )
}

/// A release with its tracks, credits and labels.
pub fn release_url(id: &str) -> String {
    format!("{API_BASE}/release/{id}?fmt=json&inc=recordings+artist-credits+artist-rels+labels")
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct CreditedArtist {
    id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Credit {
    name: String,
    joinphrase: Option<String>,
    artist: Option<CreditedArtist>,
}

/// Who wrote and who read, from an artist credit: those credited after a
/// join phrase like " read by " read it, the rest wrote it.
fn split_credit(credit: &[Credit]) -> (Vec<Person>, Vec<Person>) {
    let mut authors = Vec::new();
    let mut narrators = Vec::new();
    let mut reading = false;
    for entry in credit {
        let person = Person {
            name: entry.name.trim().to_string(),
            id: entry.artist.as_ref().and_then(|a| a.id.clone()),
        };
        if !person.name.is_empty() {
            if reading {
                narrators.push(person);
            } else {
                authors.push(person);
            }
        }
        let join = entry
            .joinphrase
            .as_deref()
            .unwrap_or_default()
            .to_lowercase();
        if NARRATED.iter().any(|phrase| join.contains(phrase)) {
            reading = true;
        }
    }
    (authors, narrators)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    /// The artist's MBID.
    pub id: Option<String>,
}

fn is_book(types: &[String]) -> bool {
    types.iter().any(|t| BOOK_TYPES.contains(&t.as_str()))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SearchGroup {
    id: String,
    title: String,
    #[serde(rename = "first-release-date")]
    first_release_date: Option<String>,
    #[serde(rename = "secondary-types")]
    secondary_types: Vec<String>,
    #[serde(rename = "artist-credit")]
    artist_credit: Vec<Credit>,
}

/// One audiobook a search found.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub id: String,
    pub title: String,
    pub year: Option<i32>,
    pub confidence: f32,
}

/// The audiobooks among a release-group search's answers, each scored
/// against `title` and `hints` by title, author and narrator.
///
/// # Errors
/// The body isn't a release-group search.
pub fn parse_search(body: &[u8], title: &str, hints: &Hints) -> Result<Vec<Found>, String> {
    #[derive(Deserialize)]
    struct Response {
        #[serde(rename = "release-groups", default)]
        release_groups: Vec<SearchGroup>,
    }
    let response: Response =
        serde_json::from_slice(body).map_err(|e| format!("parse audiobook search: {e}"))?;
    Ok(response
        .release_groups
        .into_iter()
        .filter(|g| is_book(&g.secondary_types))
        .map(|g| {
            let (authors, narrators) = split_credit(&g.artist_credit);
            let names =
                |people: &[Person]| people.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
            let evidence = Evidence {
                title: book::title_similarity(title, &g.title),
                author: book::names_match(&hints.authors, &names(&authors)),
                // Each reading is a group of its own, so one crediting no
                // reader isn't the file's when the file names one.
                narrator: (!hints.narrators.is_empty()).then(|| {
                    book::names_match(&hints.narrators, &names(&narrators)).unwrap_or(0.0)
                }),
                language_matches: None,
                runtime_delta_ms: None,
            };
            Found {
                year: g.first_release_date.as_deref().and_then(book::year_of),
                id: g.id,
                title: g.title,
                confidence: evidence.confidence(),
            }
        })
        .collect())
}

/// The release a release search found, with its group, when the group is an
/// audiobook.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundRelease {
    pub release: String,
    pub group: String,
    pub title: String,
}

/// The first release of a release search whose group is an audiobook.
///
/// # Errors
/// The body isn't a release search.
pub fn parse_release_search(body: &[u8]) -> Result<Option<FoundRelease>, String> {
    #[derive(Deserialize)]
    struct Group {
        id: String,
        #[serde(rename = "secondary-types", default)]
        secondary_types: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Release {
        id: String,
        title: String,
        #[serde(rename = "release-group")]
        release_group: Option<Group>,
    }
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        releases: Vec<Release>,
    }
    let response: Response =
        serde_json::from_slice(body).map_err(|e| format!("parse release search: {e}"))?;
    Ok(response.releases.into_iter().find_map(|r| {
        let group = r.release_group.filter(|g| is_book(&g.secondary_types))?;
        Some(FoundRelease {
            release: r.id,
            group: group.id,
            title: r.title,
        })
    }))
}

/// Whether a release-group lookup is an audiobook's.
pub fn is_audiobook(body: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Group {
        #[serde(rename = "secondary-types", default)]
        secondary_types: Vec<String>,
    }
    serde_json::from_slice::<Group>(body).is_ok_and(|g| is_book(&g.secondary_types))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SeriesTarget {
    id: String,
    name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Relation {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "target-type")]
    target_type: String,
    direction: Option<String>,
    series: Option<SeriesTarget>,
    #[serde(rename = "attribute-values")]
    attribute_values: std::collections::BTreeMap<String, String>,
    attributes: Vec<String>,
    artist: Option<ArtistTarget>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ArtistTarget {
    id: Option<String>,
    name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct GroupRelease {
    id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Genre {
    name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct RatingResponse {
    value: Option<f32>,
    #[serde(rename = "votes-count")]
    votes_count: u64,
}

/// An audiobook's release group, as [`group_url`] reads it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Group {
    id: String,
    title: String,
    #[serde(rename = "first-release-date")]
    first_release_date: Option<String>,
    #[serde(rename = "secondary-types")]
    secondary_types: Vec<String>,
    #[serde(rename = "artist-credit")]
    artist_credit: Vec<Credit>,
    releases: Vec<GroupRelease>,
    relations: Vec<Relation>,
    genres: Vec<Genre>,
    rating: Option<RatingResponse>,
}

impl Group {
    /// The release whose tracks are the book's chapters when nothing else
    /// says which: the group's only one.
    pub fn only_release(&self) -> Option<&str> {
        match self.releases.as_slice() {
            [only] => Some(only.id.as_str()),
            _ => None,
        }
    }
}

/// # Errors
/// The body isn't a release group.
pub fn parse_group(body: &[u8]) -> Result<Group, String> {
    let group: Group =
        serde_json::from_slice(body).map_err(|e| format!("parse release group: {e}"))?;
    if group.id.is_empty() {
        return Err("release group without an id".into());
    }
    Ok(group)
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Track {
    title: String,
    length: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Medium {
    position: Option<u32>,
    tracks: Vec<Track>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Label {
    name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct LabelInfo {
    label: Option<Label>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct TextRepresentation {
    language: Option<String>,
}

/// One release of an audiobook, as [`release_url`] reads it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Release {
    id: String,
    date: Option<String>,
    asin: Option<String>,
    barcode: Option<String>,
    media: Vec<Medium>,
    #[serde(rename = "label-info")]
    label_info: Vec<LabelInfo>,
    #[serde(rename = "text-representation")]
    text_representation: Option<TextRepresentation>,
    relations: Vec<Relation>,
}

/// # Errors
/// The body isn't a release.
pub fn parse_release(body: &[u8]) -> Result<Release, String> {
    let release: Release =
        serde_json::from_slice(body).map_err(|e| format!("parse release: {e}"))?;
    if release.id.is_empty() {
        return Err("release without an id".into());
    }
    Ok(release)
}

/// A chapter, one track of the release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    pub title: String,
    pub start_ms: i64,
    pub length_ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub position: Option<String>,
    pub id: String,
}

/// What an audiobook's payload says, from its group and, when one is
/// known, the release its chapters come from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Payload {
    pub group: String,
    pub release: Option<String>,
    pub asin: Option<String>,
    pub isbn: Option<String>,
    pub title: String,
    pub release_date: Option<String>,
    pub authors: Vec<Person>,
    pub narrators: Vec<Person>,
    pub genres: Vec<String>,
    pub series: Vec<Series>,
    pub publisher: Option<String>,
    pub language: Option<String>,
    pub dramatized: bool,
    /// The release's tracks, and the runtime they add up to.
    pub chapters: Vec<Chapter>,
    pub chapters_runtime_ms: Option<i64>,
    /// MusicBrainz users' average, out of 5, and how many.
    pub rating: Option<(f32, u64)>,
}

/// A series name without the reader MusicBrainz names its audiobook series
/// after ("Harry Potter, read by Stephen Fry").
fn series_name(name: &str) -> String {
    let lower = name.to_lowercase();
    let cut = NARRATED
        .iter()
        .filter_map(|phrase| lower.find(phrase))
        .min()
        .unwrap_or(name.len());
    name[..cut]
        .trim_end_matches([' ', ',', '(', '-', ';'])
        .trim()
        .to_string()
}

/// The release's tracks in play order as chapters, when every one has a
/// length; one without can't be placed, and the rest would be mistimed.
fn chapters(release: &Release) -> Option<(Vec<Chapter>, i64)> {
    let mut media: Vec<&Medium> = release.media.iter().collect();
    media.sort_by_key(|m| m.position.unwrap_or(u32::MAX));
    let mut out = Vec::new();
    let mut at = 0_i64;
    for track in media.iter().flat_map(|m| &m.tracks) {
        let length = track.length.filter(|l| *l > 0)?;
        out.push(Chapter {
            title: track.title.trim().to_string(),
            start_ms: at,
            length_ms: length,
        });
        at += length;
    }
    (!out.is_empty()).then_some((out, at))
}

pub fn payload(group: &Group, release: Option<&Release>) -> Payload {
    let (authors, mut narrators) = split_credit(&group.artist_credit);
    for relation in release.iter().flat_map(|r| &r.relations) {
        let spoken = relation.kind == "narrator"
            || (matches!(relation.kind.as_str(), "vocal" | "performer")
                && relation.attributes.iter().any(|a| a == "spoken vocals"));
        if let Some(artist) = relation.artist.as_ref().filter(|_| spoken)
            && !narrators.iter().any(|n| n.name == artist.name)
        {
            narrators.push(Person {
                name: artist.name.clone(),
                id: artist.id.clone(),
            });
        }
    }
    let series = group
        .relations
        .iter()
        .filter(|r| r.kind == "part of" && r.target_type == "series")
        .filter(|r| r.direction.as_deref() != Some("backward"))
        .filter_map(|r| {
            let target = r.series.as_ref()?;
            let name = series_name(&target.name);
            (!name.is_empty()).then(|| Series {
                name,
                position: r
                    .attribute_values
                    .get("number")
                    .and_then(|n| book::series_position(n)),
                id: target.id.clone(),
            })
        })
        .collect();
    let mut genres: Vec<String> = group
        .genres
        .iter()
        .map(|g| g.name.trim().to_string())
        .filter(|g| !g.is_empty() && g != "audiobook" && g != "audio drama")
        .collect();
    genres.truncate(MAX_GENRES);
    let chapters = release.and_then(chapters);
    Payload {
        group: group.id.clone(),
        release: release.map(|r| r.id.clone()),
        asin: release
            .and_then(|r| r.asin.as_deref())
            .map(|a| a.trim().to_ascii_uppercase())
            .filter(|a| a.len() == 10 && a.bytes().all(|b| b.is_ascii_alphanumeric())),
        isbn: release
            .and_then(|r| r.barcode.as_deref())
            .filter(|b| b.starts_with("978") || b.starts_with("979"))
            .and_then(book::isbn13),
        title: group.title.trim().to_string(),
        release_date: release
            .and_then(|r| r.date.as_deref())
            .or(group.first_release_date.as_deref())
            .and_then(book::loose_date),
        authors,
        narrators,
        genres,
        series,
        publisher: release
            .and_then(|r| r.label_info.iter().find_map(|l| l.label.as_ref()))
            .map(|l| l.name.trim().to_string())
            .filter(|n| !n.is_empty() && n != "[no label]"),
        language: release
            .and_then(|r| r.text_representation.as_ref())
            .and_then(|t| t.language.as_deref())
            .and_then(book::iso639_1),
        dramatized: group.secondary_types.iter().any(|t| t == "Audio drama"),
        chapters_runtime_ms: chapters.as_ref().map(|(_, runtime)| *runtime),
        chapters: chapters.map(|(c, _)| c).unwrap_or_default(),
        rating: group.rating.as_ref().and_then(|r| {
            r.value
                .filter(|_| r.votes_count > 0)
                .map(|v| (v, r.votes_count))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &[u8] = include_bytes!("../fixtures/audiobook_search_the_hobbit.json");
    const INGLIS: &[u8] = include_bytes!("../fixtures/audiobook_release_group_fe35c4ec.json");
    const INGLIS_2012: &[u8] = include_bytes!("../fixtures/audiobook_release_9447e309.json");
    const FRY: &[u8] = include_bytes!("../fixtures/audiobook_release_group_8742c120.json");
    const BY_ASIN: &[u8] =
        include_bytes!("../fixtures/audiobook_release_search_asin_B0099SNV7I.json");

    #[test]
    fn urls_ask_for_audiobooks_only() {
        assert!(search_url("The Hobbit").contains(
            "releasegroup%3A%22The%20Hobbit%22%20AND%20%28secondarytype%3Aaudiobook%20OR%20secondarytype%3A%22audio%20drama%22%29"
        ));
        assert_eq!(
            release_search_url("asin", "B0099SNV7I"),
            "https://musicbrainz.org/ws/2/release/?query=asin%3AB0099SNV7I&fmt=json&limit=5"
        );
    }

    #[test]
    fn a_narrator_tells_readings_of_one_book_apart() {
        let hints = Hints::parse(&[
            "author:J. R. R. Tolkien".into(),
            "narrator:Rob Inglis".into(),
        ]);
        let mut found = parse_search(SEARCH, "The Hobbit", &hints).unwrap();
        found.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
        assert_eq!(found[0].id, "fe35c4ec-b067-303c-9af1-0cc47feaab18");
        assert!(
            found[0].confidence - found[1].confidence >= 0.05,
            "{found:?}"
        );

        let no_narrator = Hints::parse(&["author:J. R. R. Tolkien".into()]);
        let found = parse_search(SEARCH, "The Hobbit", &no_narrator).unwrap();
        let best = found.iter().map(|f| f.confidence).fold(0.0, f32::max);
        assert!(
            found.iter().filter(|f| f.confidence == best).count() > 1,
            "readings by different narrators can't be told apart without one"
        );
    }

    #[test]
    fn an_asin_finds_its_release_and_group() {
        assert_eq!(
            parse_release_search(BY_ASIN).unwrap(),
            Some(FoundRelease {
                release: "9447e309-587a-4adf-8ca6-50a745aced48".into(),
                group: "fe35c4ec-b067-303c-9af1-0cc47feaab18".into(),
                title: "The Hobbit".into(),
            })
        );
        assert_eq!(parse_release_search(br#"{"releases":[]}"#).unwrap(), None);
    }

    #[test]
    fn a_release_gives_narrators_chapters_and_its_ids() {
        assert!(is_audiobook(INGLIS));
        assert!(!is_audiobook(br#"{"id":"x","secondary-types":["Live"]}"#));
        let group = parse_group(INGLIS).unwrap();
        assert_eq!(group.only_release(), None, "three releases, none chosen");
        let release = parse_release(INGLIS_2012).unwrap();
        let p = payload(&group, Some(&release));
        assert_eq!(p.title, "The Hobbit");
        assert_eq!(
            p.authors
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>(),
            ["J.R.R. Tolkien"]
        );
        assert_eq!(p.narrators[0].name, "Rob Inglis");
        assert_eq!(
            p.narrators[0].id.as_deref(),
            Some("777e1c46-9895-4647-9c5f-c3dcb7de03d7")
        );
        assert_eq!(p.asin.as_deref(), Some("B0099SNV7I"));
        assert_eq!(p.publisher.as_deref(), Some("Recorded Books"));
        assert_eq!(p.language.as_deref(), Some("en"));
        assert_eq!(p.release_date.as_deref(), Some("2012-10-09"));
        assert_eq!(p.chapters.len(), 19);
        assert_eq!(p.chapters[0].title, "Chapter 01: An Unexpected Party");
        assert_eq!(p.chapters[1].start_ms, 3_678_000);
        assert_eq!(p.chapters_runtime_ms, Some(39_110_000));
        assert!(!p.dramatized);

        let alone = payload(&group, None);
        assert!(alone.chapters.is_empty() && alone.asin.is_none());
        assert_eq!(alone.release_date.as_deref(), Some("1991"));
    }

    #[test]
    fn series_come_from_relationships_without_their_reader() {
        let group = parse_group(FRY).unwrap();
        let p = payload(&group, None);
        assert_eq!(
            p.series,
            [Series {
                name: "Harry Potter".into(),
                position: Some("1".into()),
                id: "182e5cc6-042e-46f7-859b-22879a970dd2".into(),
            }]
        );
        assert_eq!(p.narrators[0].name, "Stephen Fry");
        assert_eq!(
            series_name("The Expanse (narrated by Jefferson Mays)"),
            "The Expanse"
        );
        assert_eq!(series_name("Discworld"), "Discworld");
    }
}
