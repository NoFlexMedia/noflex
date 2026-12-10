// SPDX-License-Identifier: AGPL-3.0-only
//
// Wikidata's and Wikipedia's Action APIs: request URLs and response parsing,
// pure so they're testable off-target against recorded fixtures.
//
// An artist or an album is found on Wikidata by the MusicBrainz id it
// carries (`haswbstatement`), its item's sitelinks name its article in each
// language's Wikipedia, and that Wikipedia's `extracts` gives the article's
// lead section as plain text.

use serde::Deserialize;

pub const WIKIDATA_API: &str = "https://www.wikidata.org/w/api.php";
/// Who's asking, as Wikimedia's User-Agent policy wants: the client and
/// where to read about it. Nothing about the server or its people.
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";
/// Seconds of replication lag past which Wikimedia asks bots to wait.
const MAX_LAG: u32 = 5;
/// The longest overview kept, in characters: a lead section runs to a few
/// paragraphs, and a client shows three lines before "More".
const MAX_CHARS: usize = 4_000;

pub const WIKIDATA: &str = "wikidata";
pub const LICENSE: &str = "CC BY-SA 4.0";
pub const LICENSE_URL: &str = "https://creativecommons.org/licenses/by-sa/4.0/";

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

/// The statement that finds an item by an id it carries, in `haswbstatement`
/// form: an artist's MusicBrainz id (P434) or a release group's (P436).
/// `None` for any other id, without a request.
pub fn statement_for(namespace: &str, value: &str) -> Option<String> {
    let property = match namespace {
        "musicbrainz-artist" => "P434",
        "musicbrainz-release-group" => "P436",
        _ => return None,
    };
    let value = value.trim().to_ascii_lowercase();
    let is_mbid = value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            matches!(i, 8 | 13 | 18 | 23) == (b == b'-') && (b == b'-' || b.is_ascii_hexdigit())
        });
    is_mbid.then(|| format!("{property}={value}"))
}

/// A Wikipedia language code as written in a setting (`de`, `pt`,
/// `zh-yue`), lower-cased; `None` for anything that isn't one, so it never
/// reaches a host name.
pub fn language(raw: &str) -> Option<String> {
    let code = raw.trim().to_ascii_lowercase();
    let mut parts = code.split('-');
    let head = parts.next()?;
    let ok = (2..=3).contains(&head.len())
        && head.bytes().all(|b| b.is_ascii_lowercase())
        && parts
            .all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
    ok.then_some(code)
}

/// The languages to read, in order: the chosen one, then English.
pub fn languages(chosen: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = chosen.and_then(language).into_iter().collect();
    if !out.iter().any(|l| l == "en") {
        out.push("en".into());
    }
    out
}

fn percent_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The items carrying `statement`, best first.
pub fn search_url(statement: &str) -> String {
    format!(
        "{WIKIDATA_API}?format=json&formatversion=2&maxlag={MAX_LAG}&action=query&list=search\
         &srlimit=2&srprop=&srsearch={}",
        percent_encode(&format!("haswbstatement:{statement}"))
    )
}

/// Item `qid`'s articles in `languages`' Wikipedias.
pub fn sitelinks_url(qid: &str, languages: &[String]) -> String {
    let sites: Vec<String> = languages.iter().map(|l| site(l)).collect();
    format!(
        "{WIKIDATA_API}?format=json&formatversion=2&maxlag={MAX_LAG}&action=wbgetentities\
         &props=sitelinks&ids={qid}&sitefilter={}",
        percent_encode(&sites.join("|"))
    )
}

/// The lead section of article `title` in `language`'s Wikipedia, as plain
/// text, with its address and whether it's a disambiguation page.
pub fn extract_url(language: &str, title: &str) -> String {
    format!(
        "https://{language}.wikipedia.org/w/api.php?format=json&formatversion=2&maxlag={MAX_LAG}\
         &action=query&prop=extracts%7Cinfo%7Cpageprops&exintro=1&explaintext=1&inprop=url\
         &ppprop=disambiguation&redirects=1&titles={}",
        percent_encode(title)
    )
}

/// A language's wiki in Wikidata's sitelinks: `de` is `dewiki`, and a
/// hyphen becomes an underscore (`zh-yue` is `zh_yuewiki`).
fn site(language: &str) -> String {
    format!("{}wiki", language.replace('-', "_"))
}

/// What an Action API error says to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// Replicas are lagging; try again later.
    Lagged,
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
        _ => ApiError::Other(format!("{}: {}", error.code, error.info)),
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

/// The article an item links in the first of `languages` it has one in:
/// that language and the article's title.
pub fn parse_sitelinks(
    body: &[u8],
    qid: &str,
    languages: &[String],
) -> Result<Option<(String, String)>, ApiError> {
    #[derive(Deserialize)]
    struct Link {
        title: String,
    }
    #[derive(Deserialize)]
    struct Entity {
        #[serde(default)]
        sitelinks: std::collections::HashMap<String, Link>,
    }
    #[derive(Deserialize)]
    struct Response {
        #[serde(default)]
        entities: std::collections::HashMap<String, Entity>,
        error: Option<ErrorBody>,
    }
    let response: Response = serde_json::from_slice(body)
        .map_err(|e| ApiError::Other(format!("wikidata entities json: {e}")))?;
    if let Some(error) = response.error {
        return Err(api_error(error));
    }
    let Some(entity) = response.entities.get(qid) else {
        return Ok(None);
    };
    Ok(languages.iter().find_map(|language| {
        entity
            .sitelinks
            .get(&site(language))
            .map(|link| (language.clone(), link.title.clone()))
    }))
}

/// An article's lead section and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extract {
    pub title: String,
    pub text: String,
    pub url: String,
}

/// The lead section an `extracts` query answered, tidied ([`tidy`]). `None`
/// for a missing article, a disambiguation page, or one with no text before
/// its first heading.
pub fn parse_extract(body: &[u8]) -> Result<Option<Extract>, ApiError> {
    #[derive(Deserialize)]
    struct Page {
        title: String,
        #[serde(default)]
        missing: bool,
        extract: Option<String>,
        fullurl: Option<String>,
        pageprops: Option<serde_json::Value>,
    }
    #[derive(Deserialize)]
    struct Query {
        #[serde(default)]
        pages: Vec<Page>,
    }
    #[derive(Deserialize)]
    struct Response {
        query: Option<Query>,
        error: Option<ErrorBody>,
    }
    let response: Response = serde_json::from_slice(body)
        .map_err(|e| ApiError::Other(format!("wikipedia extract json: {e}")))?;
    if let Some(error) = response.error {
        return Err(api_error(error));
    }
    let Some(page) = response.query.and_then(|q| q.pages.into_iter().next()) else {
        return Ok(None);
    };
    let disambiguation = page
        .pageprops
        .as_ref()
        .is_some_and(|props| props.get("disambiguation").is_some());
    if page.missing || disambiguation {
        return Ok(None);
    }
    let (Some(text), Some(url)) = (page.extract.as_deref().and_then(tidy), page.fullurl) else {
        return Ok(None);
    };
    Ok(Some(Extract {
        title: page.title,
        text,
        url,
    }))
}

/// A plain-text extract as an overview: paragraphs separated by one blank
/// line, empty ones (where a template or an image stood) dropped, and cut
/// after the last whole paragraph within [`MAX_CHARS`], or at a sentence
/// when even the first runs past it.
pub fn tidy(extract: &str) -> Option<String> {
    let paragraphs: Vec<String> = extract
        .split('\n')
        .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty())
        .collect();
    let mut out = String::new();
    for paragraph in paragraphs {
        let joined = out.chars().count() + paragraph.chars().count() + 2;
        if !out.is_empty() && joined > MAX_CHARS {
            break;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&paragraph);
    }
    if out.chars().count() > MAX_CHARS {
        let cut: String = out.chars().take(MAX_CHARS).collect();
        out = match cut.rfind(". ") {
            Some(end) => cut[..=end].to_string(),
            None => format!("{}…", cut.trim_end()),
        };
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shaped like Wikimedia's answers; the article's words are made up.
    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn only_musicbrainz_ids_of_artists_and_albums_are_looked_up() {
        assert_eq!(
            statement_for("musicbrainz-artist", "B10BBBFC-CF9E-42E0-BE17-E2C3E1D2600D").as_deref(),
            Some("P434=b10bbbfc-cf9e-42e0-be17-e2c3e1d2600d")
        );
        assert_eq!(
            statement_for(
                "musicbrainz-release-group",
                "8e8a594f-2175-37c3-9839-8e3b4b5b5b5b"
            )
            .as_deref(),
            Some("P436=8e8a594f-2175-37c3-9839-8e3b4b5b5b5b")
        );
        assert_eq!(
            statement_for(
                "musicbrainz-recording",
                "8e8a594f-2175-37c3-9839-8e3b4b5b5b5b"
            ),
            None
        );
        assert_eq!(
            statement_for("musicbrainz-artist", "x|haswbstatement:P31=Q5"),
            None
        );
    }

    #[test]
    fn a_language_never_reaches_a_host_name_unless_it_is_one() {
        assert_eq!(languages(Some(" DE ")), ["de", "en"]);
        assert_eq!(languages(Some("en")), ["en"]);
        assert_eq!(languages(Some("zh-yue")), ["zh-yue", "en"]);
        assert_eq!(languages(Some("evil.example/")), ["en"]);
        assert_eq!(languages(None), ["en"]);
        assert!(sitelinks_url("Q1299", &languages(Some("zh-yue"))).contains("zh_yuewiki%7Cenwiki"));
    }

    #[test]
    fn an_mbid_finds_the_item_and_its_articles() {
        let found = parse_search(&fixture("search_p434_beatles.json")).unwrap();
        assert_eq!(found.first().map(String::as_str), Some("Q1299"));
        let langs = languages(Some("de"));
        assert_eq!(
            parse_sitelinks(&fixture("sitelinks_q1299.json"), "Q1299", &langs).unwrap(),
            Some(("de".into(), "The Beatles".into()))
        );
        // An item without an article in either language has none to give.
        assert_eq!(
            parse_sitelinks(
                &fixture("sitelinks_q1299.json"),
                "Q1299",
                &languages(Some("xx"))
            )
            .unwrap()
            .map(|(l, _)| l),
            Some("en".into())
        );
        assert_eq!(
            parse_sitelinks(br#"{"entities":{"Q1":{"sitelinks":{}}}}"#, "Q1", &langs).unwrap(),
            None
        );
    }

    #[test]
    fn the_lead_section_is_the_overview() {
        let extract = parse_extract(&fixture("extract_en_the_beatles.json"))
            .unwrap()
            .expect("an article");
        assert_eq!(extract.title, "The Beatles");
        assert_eq!(extract.url, "https://en.wikipedia.org/wiki/The_Beatles");
        assert!(
            extract
                .text
                .starts_with("The Example Band were a rock band")
        );
        assert!(!extract.text.contains("\n\n\n"));
        assert!(extract.text.chars().count() <= MAX_CHARS);
    }

    #[test]
    fn a_missing_or_disambiguation_page_is_no_overview() {
        assert_eq!(
            parse_extract(br#"{"query":{"pages":[{"title":"Nope","missing":true}]}}"#).unwrap(),
            None
        );
        let disambiguation = br#"{"query":{"pages":[{"title":"Low","extract":"Low may refer to:",
            "fullurl":"https://en.wikipedia.org/wiki/Low","pageprops":{"disambiguation":""}}]}}"#;
        assert_eq!(parse_extract(disambiguation).unwrap(), None);
        assert_eq!(
            parse_extract(br#"{"error":{"code":"maxlag","info":"Waiting"}}"#),
            Err(ApiError::Lagged)
        );
    }

    #[test]
    fn a_long_extract_ends_at_a_paragraph_or_a_sentence() {
        let paragraph = "Word ".repeat(300).trim().to_string() + ".";
        let text = format!("{paragraph}\n\n\n{paragraph}\n \n{paragraph}");
        let tidied = tidy(&text).unwrap();
        assert_eq!(
            tidied.matches("\n\n").count(),
            1,
            "two whole paragraphs fit, not three"
        );
        let long = "One sentence here. ".repeat(400);
        let cut = tidy(&long).unwrap();
        assert!(cut.ends_with("here."));
        assert!(cut.chars().count() <= MAX_CHARS);
        assert_eq!(tidy(" \n \n"), None);
    }
}
