// SPDX-License-Identifier: AGPL-3.0-only
//
// Project Gutenberg's per-book RDF: its URL and parsing, pure so it is
// testable off-target against recorded files.
//
// An ebook's id is its number. Gutenberg asks robots to use its catalog
// files rather than the website, and offers no search API to them, so the
// plugin matches only the ebook the scanner names (`gutenberg:<n>`, from an
// EPUB whose identifier is a gutenberg.org URL) and reads that book's RDF.

use roxmltree::{Document, Node};

use crate::book;

pub const BASE: &str = "https://www.gutenberg.org";
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";
/// Where a request may be redirected.
pub const HOSTS: &[&str] = &["www.gutenberg.org", "gutenberg.org"];

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DCTERMS: &str = "http://purl.org/dc/terms/";
const PGTERMS: &str = "http://www.gutenberg.org/2009/pgterms/";
const DCAM: &str = "http://purl.org/dc/dcam/";
const MARCREL: &str = "http://id.loc.gov/vocabulary/relators/";
const LCSH: &str = "http://purl.org/dc/terms/LCSH";
const MAX_GENRES: usize = 10;
const MAX_KEYWORDS: usize = 15;

pub fn headers() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/rdf+xml".into()),
        ("user-agent".into(), USER_AGENT.into()),
    ]
}

pub fn rdf_url(number: u64) -> String {
    format!("{BASE}/cache/epub/{number}/pg{number}.rdf")
}

/// An ebook number from a plugin id.
pub fn number(raw: &str) -> Option<u64> {
    raw.trim().parse().ok().filter(|n| *n > 0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub name: String,
    pub role: &'static str,
    /// Gutenberg's agent number.
    pub agent: Option<u64>,
    /// Birth and death years, ISO 8601 `YYYY`.
    pub born: Option<String>,
    pub died: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ebook {
    pub number: u64,
    pub title: String,
    pub subtitle: Option<String>,
    pub original_title: Option<String>,
    /// The year a summary says the work was first published.
    pub year: Option<i32>,
    /// When Gutenberg released the ebook.
    pub issued: Option<String>,
    pub overview: Option<String>,
    pub genres: Vec<String>,
    pub keywords: Vec<String>,
    pub people: Vec<Person>,
    pub language: Option<String>,
    /// A recording rather than a text: Gutenberg has human-read audiobooks
    /// too.
    pub is_sound: bool,
    pub cover: Option<String>,
}

fn is(node: &Node, ns: &str, name: &str) -> bool {
    node.is_element() && node.tag_name().namespace() == Some(ns) && node.tag_name().name() == name
}

fn child<'a, 'i>(node: &Node<'a, 'i>, ns: &str, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|c| is(c, ns, name))
}

fn text(node: &Node) -> Option<String> {
    book::non_empty(node.text())
}

/// The `rdf:value` of a `<x><rdf:Description><rdf:value>` property, and the
/// vocabulary its description says it's from.
fn described_value(node: &Node) -> Option<(String, Option<String>)> {
    let description = child(node, RDF, "Description")?;
    let value = child(&description, RDF, "value").and_then(|v| text(&v))?;
    let vocabulary = child(&description, DCAM, "memberOf")
        .and_then(|m| m.attribute((RDF, "resource")))
        .map(str::to_string);
    Some((value, vocabulary))
}

pub fn parse(body: &[u8]) -> Result<Ebook, String> {
    let xml = std::str::from_utf8(body).map_err(|e| format!("rdf utf-8: {e}"))?;
    let doc = Document::parse(xml).map_err(|e| format!("rdf xml: {e}"))?;
    let ebook = doc
        .descendants()
        .find(|n| is(n, PGTERMS, "ebook"))
        .ok_or("rdf without an ebook")?;
    let ebook_number = ebook
        .attribute((RDF, "about"))
        .and_then(|about| about.strip_prefix("ebooks/"))
        .and_then(number)
        .ok_or("ebook without a number")?;

    let mut out = Ebook {
        number: ebook_number,
        ..Ebook::default()
    };
    let raw_title = child(&ebook, DCTERMS, "title")
        .and_then(|t| t.text().map(str::to_string))
        .ok_or("ebook without a title")?;
    // Gutenberg puts a subtitle on the title's second line.
    let mut lines = raw_title.lines().map(str::trim).filter(|l| !l.is_empty());
    out.title = lines.next().unwrap_or_default().to_string();
    let rest: Vec<&str> = lines.collect();
    out.subtitle = (!rest.is_empty()).then(|| rest.join(" "));
    if out.title.is_empty() {
        return Err("ebook without a title".into());
    }

    out.issued = child(&ebook, DCTERMS, "issued")
        .and_then(|i| text(&i))
        .as_deref()
        .and_then(book::loose_date);
    out.overview = child(&ebook, PGTERMS, "marc520").and_then(|s| text(&s));
    out.year = out.overview.as_deref().and_then(published_year);
    out.language = ebook
        .children()
        .filter(|c| is(c, DCTERMS, "language"))
        .find_map(|c| described_value(&c))
        .and_then(|(code, _)| book::iso639_1(&code));
    out.is_sound = ebook
        .children()
        .filter(|c| is(c, DCTERMS, "type"))
        .filter_map(|c| described_value(&c))
        .any(|(kind, _)| kind == "Sound");

    for node in ebook.children().filter(Node::is_element) {
        let tag = node.tag_name();
        let role = match (tag.namespace(), tag.name()) {
            (Some(DCTERMS), "creator") => Some("Author"),
            (Some(MARCREL), code) => book::normalize_role(code),
            _ => None,
        };
        let Some(role) = role else { continue };
        let Some(agent) = child(&node, PGTERMS, "agent") else {
            continue;
        };
        let Some(name) = child(&agent, PGTERMS, "name").and_then(|n| text(&n)) else {
            continue;
        };
        let name = book::natural_name(&name);
        if out.people.iter().any(|p| p.name == name && p.role == role) {
            continue;
        }
        // Gutenberg gives years alone, negative before the common era,
        // which ISO's four-digit years don't cover.
        let year = |tag| {
            child(&agent, PGTERMS, tag)
                .and_then(|n| text(&n))
                .and_then(|y| y.parse::<i32>().ok())
                .filter(|y| (1..=9999).contains(y))
                .map(|y| format!("{y:04}"))
        };
        out.people.push(Person {
            name,
            role,
            agent: agent
                .attribute((RDF, "about"))
                .and_then(|about| about.rsplit('/').next())
                .and_then(number),
            born: year("birthdate"),
            died: year("deathdate"),
        });
    }

    // A translation names its original as "<title>. <Language>".
    if out.people.iter().any(|p| p.role == "Translator") {
        out.original_title = child(&ebook, DCTERMS, "alternative")
            .and_then(|a| text(&a))
            .map(|alt| match alt.rsplit_once(". ") {
                Some((original, language)) if book::iso639_1(language).is_some() => {
                    original.to_string()
                }
                _ => alt,
            });
    }

    for shelf in ebook.children().filter(|c| is(c, PGTERMS, "bookshelf")) {
        if let Some((name, _)) = described_value(&shelf)
            && let Some(category) = name.strip_prefix("Category: ")
        {
            push_unique(&mut out.genres, category.trim(), MAX_GENRES);
        }
    }
    for subject in ebook.children().filter(|c| is(c, DCTERMS, "subject")) {
        let Some((heading, Some(vocabulary))) = described_value(&subject) else {
            continue;
        };
        if vocabulary != LCSH {
            continue;
        }
        // A heading without subdivisions names a form ("Love stories",
        // "Psychological fiction"); one with them, a topic ("Murder --
        // Fiction").
        match heading.split_once(" -- ") {
            None => push_unique(&mut out.genres, &heading, MAX_GENRES),
            Some((topic, _)) => push_unique(&mut out.keywords, topic.trim(), MAX_KEYWORDS),
        }
    }

    out.cover = ebook
        .descendants()
        .filter(|n| is(n, PGTERMS, "file"))
        .filter_map(|f| f.attribute((RDF, "about")))
        .find(|url| url.ends_with(".cover.medium.jpg"))
        .and_then(|url| book::redirect_target("", url, HOSTS));
    Ok(out)
}

fn push_unique(list: &mut Vec<String>, value: &str, max: usize) {
    if list.len() < max && !value.is_empty() && !list.iter().any(|v| v.eq_ignore_ascii_case(value))
    {
        list.push(value.to_string());
    }
}

/// The year a Gutenberg summary gives ("… is a novel published in 1813."),
/// the only original-publication date its catalog has.
fn published_year(summary: &str) -> Option<i32> {
    let at = summary.find("published in ")? + "published in ".len();
    let digits: String = summary[at..].chars().take(4).collect();
    (digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIDE: &[u8] = include_bytes!("../fixtures/pg1342.rdf");
    const CRIME: &[u8] = include_bytes!("../fixtures/pg2554.rdf");

    #[test]
    fn urls_and_ids() {
        assert_eq!(
            rdf_url(1342),
            "https://www.gutenberg.org/cache/epub/1342/pg1342.rdf"
        );
        assert_eq!(number("1342"), Some(1342));
        assert_eq!(number("0"), None);
        assert_eq!(number("12a"), None);
    }

    #[test]
    fn parses_a_novel() {
        let book = parse(PRIDE).unwrap();
        assert_eq!(book.number, 1342);
        assert_eq!(book.title, "Pride and Prejudice");
        assert_eq!(book.subtitle, None);
        assert_eq!(book.issued.as_deref(), Some("1998-06-01"));
        assert_eq!(book.year, Some(1813));
        assert_eq!(book.language.as_deref(), Some("en"));
        assert!(!book.is_sound);
        assert_eq!(
            book.people,
            [Person {
                name: "Jane Austen".into(),
                role: "Author",
                agent: Some(68),
                born: Some("1775".into()),
                died: Some("1817".into()),
            }]
        );
        assert_eq!(
            book.genres,
            [
                "Romance",
                "Novels",
                "Classics of Literature",
                "British Literature",
                "Love stories",
                "Domestic fiction",
            ]
        );
        assert!(book.keywords.contains(&"Young women".to_string()));
        assert!(
            !book.keywords.contains(&"PR".to_string()),
            "a class mark, not a subject"
        );
        assert_eq!(
            book.cover.as_deref(),
            Some("https://www.gutenberg.org/cache/epub/1342/pg1342.cover.medium.jpg")
        );
        assert!(
            book.overview
                .unwrap()
                .starts_with("\"Pride and Prejudice\" by Jane Austen")
        );
    }

    #[test]
    fn parses_a_translation() {
        let book = parse(CRIME).unwrap();
        assert_eq!(book.title, "Crime and Punishment");
        assert_eq!(
            book.original_title.as_deref(),
            Some("Prestuplenie i nakazanie")
        );
        assert_eq!(book.year, Some(1866));
        assert_eq!(
            book.people
                .iter()
                .map(|p| (p.name.as_str(), p.role))
                .collect::<Vec<_>>(),
            [
                ("Fyodor Dostoyevsky", "Author"),
                ("Constance Garnett", "Translator")
            ]
        );
        assert!(book.genres.contains(&"Psychological fiction".to_string()));
        assert!(
            book.keywords
                .contains(&"Saint Petersburg (Russia)".to_string())
        );
    }

    #[test]
    fn subtitles_and_recordings() {
        let rdf = r#"<?xml version="1.0" encoding="utf-8"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:pgterms="http://www.gutenberg.org/2009/pgterms/" xmlns:dcam="http://purl.org/dc/dcam/">
  <pgterms:ebook rdf:about="ebooks/19159">
    <dcterms:title>Alice's Adventures in Wonderland
An audio recording</dcterms:title>
    <dcterms:type><rdf:Description><dcam:memberOf rdf:resource="http://purl.org/dc/terms/DCMIType"/><rdf:value>Sound</rdf:value></rdf:Description></dcterms:type>
  </pgterms:ebook>
</rdf:RDF>"#;
        let book = parse(rdf.as_bytes()).unwrap();
        assert_eq!(book.title, "Alice's Adventures in Wonderland");
        assert_eq!(book.subtitle.as_deref(), Some("An audio recording"));
        assert!(book.is_sound);
        assert_eq!(book.cover, None);
    }

    #[test]
    fn malformed_rdf_fails() {
        assert!(parse(b"<html>").is_err());
        assert!(
            parse(b"<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"/>").is_err()
        );
    }
}
