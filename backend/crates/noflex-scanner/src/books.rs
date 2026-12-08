// SPDX-License-Identifier: AGPL-3.0-only
//
// What a book's own files say about it: an EPUB's package document, the
// `metadata.opf`, `desc.txt` and `reader.txt` that Calibre and
// Audiobookshelf leave beside a book, and an audiobook's container tags.
// MOBI and AZW3 headers, a CBZ's `ComicInfo.xml` and a PDF's information
// dictionary and XMP packet are read in their own modules.
//
// Archives are read a capped entry at a time and never trusted for sizes:
// an EPUB is a zip anyone can hand the server, and a zip bomb's entries
// claim whatever they like.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::Path,
};

use quick_xml::{
    Reader, XmlVersion,
    escape::resolve_xml_entity,
    events::{BytesStart, Event},
};

mod cbz;
mod mobi;
mod pdf;

pub(crate) use cbz::read_cbz;
pub(crate) use mobi::read_mobi;
pub(crate) use pdf::read_pdf;

/// The most of a package document or `metadata.opf` read. One with a long
/// description runs to tens of kilobytes.
const MAX_OPF_BYTES: u64 = 1024 * 1024;
/// The most of `META-INF/container.xml` read; it names one file.
const MAX_CONTAINER_BYTES: u64 = 64 * 1024;
/// The most of an EPUB's cover read. A cover past it is left out rather
/// than trusted.
pub(crate) const MAX_COVER_BYTES: u64 = 20 * 1024 * 1024;
/// The most of `desc.txt` or `reader.txt` read.
const MAX_SIDECAR_TEXT_BYTES: u64 = 64 * 1024;

/// How someone is credited on a book, as people tags' `role` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Role {
    Author,
    Narrator,
    Translator,
    Editor,
    Illustrator,
}

impl Role {
    pub(crate) fn credit(self) -> &'static str {
        match self {
            Self::Author => "Author",
            Self::Narrator => "Narrator",
            Self::Translator => "Translator",
            Self::Editor => "Editor",
            Self::Illustrator => "Illustrator",
        }
    }

    /// A MARC relator code (`aut`, `nrt`), as OPF writes roles, or the
    /// word for one.
    fn from_marc(code: &str) -> Option<Self> {
        Some(match code.trim().to_ascii_lowercase().as_str() {
            "aut" | "author" => Self::Author,
            "nrt" | "narrator" | "spk" | "reader" => Self::Narrator,
            "trl" | "translator" => Self::Translator,
            "edt" | "editor" => Self::Editor,
            "ill" | "illustrator" => Self::Illustrator,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Contributor {
    pub name: String,
    pub role: Role,
}

/// What a book's files say about it. Every field is what one source said,
/// cleaned; [`BookInfo::or`] layers sources.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BookInfo {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub contributors: Vec<Contributor>,
    /// ISBN-13, digits only.
    pub isbn: Option<String>,
    /// Upper-case.
    pub asin: Option<String>,
    /// Project Gutenberg's number for the book.
    pub gutenberg: Option<String>,
    /// ISO 639-1.
    pub language: Option<String>,
    pub publisher: Option<String>,
    /// When this edition or recording came out: `YYYY`, `YYYY-MM` or
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    /// Plain text, paragraphs apart by blank lines.
    pub description: Option<String>,
    pub subjects: Vec<String>,
    pub series: Option<String>,
    /// As written (`"3"`, `"2.5"`).
    pub series_position: Option<String>,
    pub abridged: Option<bool>,
    /// An EPUB's cover, as the name of its zip entry.
    pub cover: Option<String>,
}

impl BookInfo {
    /// `self`, with what it doesn't say taken from `under`. Contributors are
    /// taken a role at a time: a sidecar naming only the narrator keeps the
    /// file's authors.
    pub(crate) fn or(mut self, under: BookInfo) -> BookInfo {
        fn fill<T>(into: &mut Option<T>, from: Option<T>) {
            if into.is_none() {
                *into = from;
            }
        }
        fill(&mut self.title, under.title);
        fill(&mut self.subtitle, under.subtitle);
        fill(&mut self.isbn, under.isbn);
        fill(&mut self.asin, under.asin);
        fill(&mut self.gutenberg, under.gutenberg);
        fill(&mut self.language, under.language);
        fill(&mut self.publisher, under.publisher);
        fill(&mut self.date, under.date);
        fill(&mut self.description, under.description);
        if self.series.is_none() {
            self.series = under.series;
            self.series_position = under.series_position;
        }
        fill(&mut self.abridged, under.abridged);
        fill(&mut self.cover, under.cover);
        if self.subjects.is_empty() {
            self.subjects = under.subjects;
        }
        for contributor in under.contributors {
            if !self.contributors.iter().any(|c| c.role == contributor.role) {
                self.contributors.push(contributor);
            }
        }
        self.contributors.sort_by_key(|c| c.role as u8);
        self
    }

    /// The people credited in `role`, in the order their source lists them.
    pub(crate) fn names(&self, role: Role) -> impl Iterator<Item = &str> {
        self.contributors
            .iter()
            .filter(move |c| c.role == role)
            .map(|c| c.name.as_str())
    }

    fn credit(&mut self, role: Role, name: &str) {
        let name = name.trim();
        if !name.is_empty()
            && !self
                .contributors
                .iter()
                .any(|c| c.role == role && c.name == name)
        {
            self.contributors.push(Contributor {
                name: name.to_string(),
                role,
            });
        }
    }

    /// Take what an identifier names: an ISBN, an ASIN, or a Gutenberg
    /// number, by its `scheme` or by its spelling.
    fn identify(&mut self, scheme: Option<&str>, value: &str) {
        let value = value.trim();
        let lower = value.to_ascii_lowercase();
        let scheme = scheme.map(str::to_ascii_lowercase);
        match scheme.as_deref() {
            Some("isbn") => {
                if self.isbn.is_none() {
                    self.isbn = normalize_isbn(value);
                }
                return;
            }
            Some("asin" | "amazon" | "mobi-asin" | "audible") => {
                if self.asin.is_none() {
                    self.asin = normalize_asin(value);
                }
                return;
            }
            _ => {}
        }
        if let Some(isbn) = lower
            .strip_prefix("urn:isbn:")
            .or(lower.strip_prefix("isbn:"))
        {
            if self.isbn.is_none() {
                self.isbn = normalize_isbn(isbn);
            }
        } else if let Some(rest) = lower.split("gutenberg.org/").nth(1) {
            let number = rest
                .trim_start_matches("ebooks/")
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap_or_default();
            if !number.is_empty() && self.gutenberg.is_none() {
                self.gutenberg = Some(number.trim_start_matches('0').to_string());
            }
        } else if let Some(asin) = lower.strip_prefix("urn:asin:") {
            if self.asin.is_none() {
                self.asin = normalize_asin(asin);
            }
        } else if self.isbn.is_none() {
            // Calibre often writes a bare ISBN with no scheme; a UUID or a
            // calibre id never passes the check digit.
            self.isbn = normalize_isbn(value);
        }
    }
}

/// `raw` as an ISBN-13; see [`noflex_core::text::isbn13`].
pub(crate) fn normalize_isbn(raw: &str) -> Option<String> {
    noflex_core::text::isbn13(raw)
}

/// `raw` as an ASIN: ten letters and digits, upper-case.
pub(crate) fn normalize_asin(raw: &str) -> Option<String> {
    let asin = raw.trim().to_ascii_uppercase();
    (asin.len() == 10 && asin.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(asin)
}

/// `raw` as `YYYY`, `YYYY-MM` or `YYYY-MM-DD`, from however it's written
/// (`2008-07-25T00:00:00+00:00`, `2008`). Calibre writes `0101-01-01` for
/// an unknown date, so years before 1000 are left out.
pub(crate) fn normalize_date(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let year: i32 = raw.get(..4)?.parse().ok()?;
    if year < 1000 {
        return None;
    }
    let well_formed = |len: usize| {
        raw.get(..len).is_some_and(|part| {
            part.bytes().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
        })
    };
    [10, 7, 4]
        .into_iter()
        .find(|len| well_formed(*len))
        .map(|len| raw[..len].to_string())
}

/// Plain text from a description that may be HTML, as Calibre and Audible
/// write them: block ends become paragraph breaks, tags go, and the common
/// entities are resolved.
pub(crate) fn plain_text(html: &str) -> Option<String> {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[open + 1..open + close]
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(
            tag.as_str(),
            "p" | "br" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "blockquote"
        ) {
            out.push('\n');
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    let out = out
        .replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let paragraphs: Vec<String> = out
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect();
    (!paragraphs.is_empty()).then(|| paragraphs.join("\n\n"))
}

/// Up to `cap` bytes of `reader`, or an error past it: what's read is
/// never trusted to be the length it claims.
fn read_capped(reader: impl Read, cap: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "entry is larger than allowed",
        ));
    }
    Ok(bytes)
}

/// What an EPUB's package document says, with its cover as a zip entry.
pub(crate) fn read_epub(path: &Path) -> io::Result<BookInfo> {
    let mut zip = zip::ZipArchive::new(File::open(path)?).map_err(io::Error::other)?;
    let container = read_capped(
        zip.by_name("META-INF/container.xml")
            .map_err(io::Error::other)?,
        MAX_CONTAINER_BYTES,
    )?;
    let package = rootfile(&container)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no package document"))?;
    let opf = read_capped(
        zip.by_name(&package).map_err(io::Error::other)?,
        MAX_OPF_BYTES,
    )?;
    let base = package.rsplit_once('/').map_or("", |(dir, _)| dir);
    Ok(parse_opf(&opf, base))
}

/// Up to [`MAX_COVER_BYTES`] of the EPUB at `path`'s entry `name`.
pub(crate) fn read_epub_entry(path: &Path, name: &str) -> io::Result<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(File::open(path)?).map_err(io::Error::other)?;
    let entry = zip.by_name(name).map_err(io::Error::other)?;
    read_capped(entry, MAX_COVER_BYTES)
}

/// The package document `META-INF/container.xml` names first.
fn rootfile(container: &[u8]) -> Option<String> {
    let mut reader = Reader::from_reader(container);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf).ok()? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "rootfile" => {
                return attribute(&e, "full-path").map(|p| p.trim_start_matches('/').to_string());
            }
            Event::Eof => return None,
            _ => {}
        }
        buf.clear();
    }
}

/// `name`'s value on `e`, by its local name, entities resolved.
fn attribute(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes().flatten().find_map(|attr| {
        (attr.key.local_name().as_ref() == name)
            .then(|| attr.normalized_value(XmlVersion::Implicit1_0).ok())
            .flatten()
            .map(|v| v.trim().to_string())
    })
}

/// A `dc:` element or EPUB 3 `meta` being read, with what refines it.
#[derive(Default)]
struct Element {
    name: String,
    id: Option<String>,
    role: Option<String>,
    scheme: Option<String>,
    /// An EPUB 3 `meta`'s `property` and the id it `refines`.
    property: Option<String>,
    refines: Option<String>,
    text: String,
}

/// What a package document or a `metadata.opf` says. `base` is the
/// document's folder within its EPUB, which its manifest's paths are
/// relative to; empty beside a book.
pub(crate) fn parse_opf(xml: &[u8], base: &str) -> BookInfo {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut elements: Vec<Element> = Vec::new();
    let mut open: Option<Element> = None;
    let mut calibre: BTreeMap<String, String> = BTreeMap::new();
    let mut manifest: Vec<(String, String, Option<String>)> = Vec::new();
    let mut cover_id = None;
    // What was read before a fault still says something.
    while let Ok(event) = reader.read_event_into(&mut buf) {
        let (e, empty) = match event {
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::Text(e) => {
                if let Some(open) = &mut open {
                    open.text.push_str(&e);
                }
                buf.clear();
                continue;
            }
            Event::CData(e) => {
                if let Some(open) = &mut open {
                    open.text.push_str(&e);
                }
                buf.clear();
                continue;
            }
            Event::GeneralRef(e) => {
                if let Some(open) = &mut open {
                    match e.resolve_char_ref() {
                        Ok(Some(c)) => open.text.push(c),
                        _ => {
                            if let Some(entity) = resolve_xml_entity(&e) {
                                open.text.push_str(entity);
                            }
                        }
                    }
                }
                buf.clear();
                continue;
            }
            Event::End(_) => {
                if let Some(element) = open.take() {
                    elements.push(element);
                }
                buf.clear();
                continue;
            }
            Event::Eof => break,
            _ => {
                buf.clear();
                continue;
            }
        };
        let local = e.local_name().as_ref().to_string();
        match local.as_str() {
            "title" | "creator" | "contributor" | "identifier" | "language" | "publisher"
            | "date" | "description" | "subject" => {
                open = Some(Element {
                    name: local,
                    id: attribute(&e, "id"),
                    role: attribute(&e, "role"),
                    scheme: attribute(&e, "scheme"),
                    ..Default::default()
                });
            }
            "meta" => {
                if let (Some(name), Some(content)) =
                    (attribute(&e, "name"), attribute(&e, "content"))
                {
                    if name == "cover" {
                        cover_id = Some(content);
                    } else {
                        calibre.insert(name, content);
                    }
                } else if let Some(property) = attribute(&e, "property") {
                    open = Some(Element {
                        name: local,
                        id: attribute(&e, "id"),
                        scheme: attribute(&e, "scheme"),
                        property: Some(property),
                        refines: attribute(&e, "refines")
                            .map(|r| r.trim_start_matches('#').to_string()),
                        ..Default::default()
                    });
                }
            }
            "item" => {
                if let (Some(id), Some(href)) = (attribute(&e, "id"), attribute(&e, "href")) {
                    manifest.push((id, href, attribute(&e, "properties")));
                }
            }
            _ => {}
        }
        // An empty element says nothing, and has no end to close it by.
        if empty {
            open = None;
        }
        buf.clear();
    }

    let refinement = |id: &Option<String>, property: &str| {
        let id = id.as_deref()?;
        elements.iter().find_map(|e| {
            (e.refines.as_deref() == Some(id) && e.property.as_deref() == Some(property))
                .then(|| e.text.trim().to_string())
        })
    };

    let mut info = BookInfo::default();
    for element in &elements {
        let text = element.text.trim();
        if text.is_empty() {
            continue;
        }
        match element.name.as_str() {
            "title" => {
                let slot = if refinement(&element.id, "title-type").as_deref() == Some("subtitle") {
                    &mut info.subtitle
                } else {
                    &mut info.title
                };
                slot.get_or_insert_with(|| text.to_string());
            }
            "creator" | "contributor" => {
                let role = element
                    .role
                    .clone()
                    .or_else(|| refinement(&element.id, "role"))
                    .and_then(|r| Role::from_marc(&r))
                    .or((element.name == "creator").then_some(Role::Author));
                if let Some(role) = role {
                    info.credit(role, text);
                }
            }
            "identifier" => {
                let scheme = element
                    .scheme
                    .clone()
                    .or_else(|| refinement(&element.id, "identifier-type"));
                info.identify(scheme.as_deref(), text);
            }
            "language" => {
                if info.language.is_none() {
                    info.language = noflex_core::text::iso639_1(text);
                }
            }
            "publisher" => {
                info.publisher.get_or_insert_with(|| text.to_string());
            }
            "date" => {
                if info.date.is_none() {
                    info.date = normalize_date(text);
                }
            }
            "description" => {
                if info.description.is_none() {
                    info.description = plain_text(text);
                }
            }
            "subject" => {
                if !info.subjects.iter().any(|s| s == text) {
                    info.subjects.push(text.to_string());
                }
            }
            "meta" if element.property.as_deref() == Some("belongs-to-collection") => {
                let kind = refinement(&element.id, "collection-type");
                if info.series.is_none() && kind.as_deref().is_none_or(|k| k == "series") {
                    info.series = Some(text.to_string());
                    info.series_position = refinement(&element.id, "group-position");
                }
            }
            _ => {}
        }
    }
    if let Some(series) = calibre.get("calibre:series").filter(|s| !s.is_empty()) {
        info.series = Some(series.clone());
        info.series_position = calibre
            .get("calibre:series_index")
            .map(|index| series_position(index));
    }
    let cover = manifest
        .iter()
        .find(|(_, _, properties)| {
            properties
                .as_deref()
                .is_some_and(|p| p.split_whitespace().any(|p| p == "cover-image"))
        })
        .or_else(|| {
            let id = cover_id.as_deref()?;
            manifest.iter().find(|(item, _, _)| item == id)
        })
        .map(|(_, href, _)| href);
    info.cover = cover.map(|href| {
        let href = percent_decode(href);
        if base.is_empty() {
            href
        } else {
            format!("{base}/{href}")
        }
    });
    info
}

/// Calibre writes a position as a float (`3.0`); a whole one reads as the
/// whole number.
fn series_position(index: &str) -> String {
    let index = index.trim();
    match index.parse::<f64>() {
        Ok(n) if n.fract() == 0.0 && n.is_finite() => format!("{}", n as i64),
        _ => index.to_string(),
    }
}

/// `href` with its `%XX` escapes decoded, as manifests escape spaces.
fn percent_decode(href: &str) -> String {
    let bytes = href.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = href
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| href.to_string())
}

/// What an audiobook's container tags say, as audiobook tools write them:
/// `album` the book (then `title`), `album_artist` or `artist` the authors,
/// `narrator` or `composer` the narrators, `series` and `series-part` (or
/// iTunes' `MVNM` and `MVIN`) the series.
pub(crate) fn from_tags(tags: &BTreeMap<String, String>) -> BookInfo {
    let tag = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| tags.get(*key))
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
    };
    let mut info = BookInfo {
        title: tag(&["album", "title"]).map(str::to_string),
        subtitle: tag(&["subtitle"]).map(str::to_string),
        isbn: tag(&["isbn"]).and_then(normalize_isbn),
        asin: tag(&["asin", "audible_asin", "audibleasin", "cdek"]).and_then(normalize_asin),
        language: tag(&["language", "lang"]).and_then(noflex_core::text::iso639_1),
        publisher: tag(&["publisher", "label"]).map(str::to_string),
        date: tag(&["date", "year", "originaldate", "releasedate"]).and_then(normalize_date),
        description: tag(&["description", "synopsis", "desc", "comment"]).and_then(plain_text),
        series: tag(&["series", "mvnm", "movementname"]).map(str::to_string),
        series_position: tag(&[
            "series-part",
            "seriespart",
            "series_part",
            "mvin",
            "movement",
        ])
        .map(series_position),
        ..Default::default()
    };
    if info.series.is_none() {
        info.series_position = None;
    }
    for name in tag(&["album_artist", "albumartist", "album artist", "artist"])
        .map(split_names)
        .unwrap_or_default()
    {
        info.credit(Role::Author, &name);
    }
    for name in tag(&["narrator", "narratedby", "narrated_by", "composer"])
        .map(split_names)
        .unwrap_or_default()
    {
        info.credit(Role::Narrator, &name);
    }
    if let Some(genres) = tag(&["genre"]) {
        info.subjects = genres
            .split([';', '/'])
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(str::to_string)
            .collect();
    }
    info
}

/// People named in one tag: apart by `;`, `/` or ` & `, or by commas where
/// each piece is a whole name rather than "Last, First".
pub(crate) fn split_names(value: &str) -> Vec<String> {
    let pieces: Vec<&str> = value
        .split([';', '/'])
        .flat_map(|piece| piece.split(" & "))
        .map(str::trim)
        .filter(|piece| !piece.is_empty())
        .collect();
    pieces
        .into_iter()
        .flat_map(|piece| {
            let commas: Vec<&str> = piece.split(',').map(str::trim).collect();
            if commas.len() > 1 && commas.iter().all(|name| name.contains(' ')) {
                commas
            } else {
                vec![piece]
            }
        })
        .map(str::to_string)
        .collect()
}

/// What the sidecars in a book's folder say: `metadata.opf` (Calibre's,
/// Audiobookshelf's), then `desc.txt` for the description and
/// `reader.txt` for the narrators where the OPF doesn't say. Missing or
/// unreadable sidecars say nothing.
pub(crate) fn read_sidecars(dir: &Path) -> BookInfo {
    let read = |name: &str, cap: u64| -> Option<Vec<u8>> {
        let file = File::open(dir.join(name)).ok()?;
        read_capped(file, cap).ok()
    };
    let opf = read("metadata.opf", MAX_OPF_BYTES)
        .map(|xml| parse_opf(&xml, ""))
        .unwrap_or_default();
    let mut texts = BookInfo {
        description: read("desc.txt", MAX_SIDECAR_TEXT_BYTES)
            .and_then(|bytes| plain_text(&String::from_utf8_lossy(&bytes))),
        ..Default::default()
    };
    if let Some(bytes) = read("reader.txt", MAX_SIDECAR_TEXT_BYTES) {
        for name in String::from_utf8_lossy(&bytes)
            .lines()
            .flat_map(split_names)
        {
            texts.credit(Role::Narrator, &name);
        }
    }
    BookInfo {
        // An OPF's cover names a file in its EPUB, never one beside it.
        cover: None,
        ..opf
    }
    .or(texts)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const CALIBRE_OPF: &str = r#"<?xml version='1.0' encoding='utf-8'?>
<package xmlns="http://www.idpf.org/2007/opf" unique-identifier="uuid_id" version="2.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:identifier opf:scheme="calibre" id="calibre_id">42</dc:identifier>
    <dc:identifier opf:scheme="uuid" id="uuid_id">0b7c6ed4-8d6f-4b9a-9b8d-6f3b8e0f2a11</dc:identifier>
    <dc:title>The Well of Ascension</dc:title>
    <dc:creator opf:file-as="Sanderson, Brandon" opf:role="aut">Brandon Sanderson</dc:creator>
    <dc:contributor opf:role="nrt">Michael Kramer</dc:contributor>
    <dc:contributor opf:role="bkp">calibre (7.0.0) [https://calibre-ebook.com]</dc:contributor>
    <dc:date>2007-08-21T04:00:00+00:00</dc:date>
    <dc:description>&lt;p&gt;Vin &amp;amp; Elend&lt;/p&gt;&lt;p&gt;rule Luthadel.&lt;/p&gt;</dc:description>
    <dc:publisher>Tor Books</dc:publisher>
    <dc:identifier opf:scheme="ISBN">0-7653-1688-9</dc:identifier>
    <dc:identifier opf:scheme="AMAZON">b000sem3qe</dc:identifier>
    <dc:language>eng</dc:language>
    <dc:subject>Fantasy</dc:subject>
    <dc:subject>Epic</dc:subject>
    <meta name="calibre:series" content="Mistborn"/>
    <meta name="calibre:series_index" content="2.0"/>
    <meta name="cover" content="cover"/>
  </metadata>
  <guide><reference href="cover.jpg" title="Cover" type="cover"/></guide>
</package>"#;

    const EPUB3_OPF: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">http://www.gutenberg.org/ebooks/1342</dc:identifier>
    <dc:title id="t1">Pride and Prejudice</dc:title>
    <meta refines="#t1" property="title-type">main</meta>
    <dc:title id="t2">A Novel</dc:title>
    <meta refines="#t2" property="title-type">subtitle</meta>
    <dc:creator id="c1">Jane Austen</dc:creator>
    <meta refines="#c1" property="role" scheme="marc:relators">aut</meta>
    <dc:creator id="c2">Hugh Thomson</dc:creator>
    <meta refines="#c2" property="role" scheme="marc:relators">ill</meta>
    <dc:language>en</dc:language>
    <meta property="belongs-to-collection" id="s1">Austen's Novels</meta>
    <meta refines="#s1" property="collection-type">series</meta>
    <meta refines="#s1" property="group-position">2</meta>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="img" href="images/cover%20front.jpg" media-type="image/jpeg" properties="cover-image"/>
  </manifest>
</package>"##;

    #[test]
    fn a_calibre_opf_says_who_what_and_which_series() {
        let info = parse_opf(CALIBRE_OPF.as_bytes(), "");
        assert_eq!(info.title.as_deref(), Some("The Well of Ascension"));
        assert_eq!(
            info.names(Role::Author).collect::<Vec<_>>(),
            ["Brandon Sanderson"]
        );
        assert_eq!(
            info.names(Role::Narrator).collect::<Vec<_>>(),
            ["Michael Kramer"]
        );
        assert_eq!(
            info.contributors.len(),
            2,
            "calibre itself is no contributor"
        );
        assert_eq!(info.isbn.as_deref(), Some("9780765316882"));
        assert_eq!(info.asin.as_deref(), Some("B000SEM3QE"));
        assert_eq!(info.language.as_deref(), Some("en"));
        assert_eq!(info.publisher.as_deref(), Some("Tor Books"));
        assert_eq!(info.date.as_deref(), Some("2007-08-21"));
        assert_eq!(
            info.description.as_deref(),
            Some("Vin & Elend\n\nrule Luthadel.")
        );
        assert_eq!(info.subjects, ["Fantasy", "Epic"]);
        assert_eq!(info.series.as_deref(), Some("Mistborn"));
        assert_eq!(info.series_position.as_deref(), Some("2"));
        assert_eq!(info.cover, None, "the cover id names no manifest item");
    }

    #[test]
    fn an_epub3_package_refines_titles_roles_and_collections() {
        let info = parse_opf(EPUB3_OPF.as_bytes(), "OEBPS");
        assert_eq!(info.title.as_deref(), Some("Pride and Prejudice"));
        assert_eq!(info.subtitle.as_deref(), Some("A Novel"));
        assert_eq!(
            info.names(Role::Author).collect::<Vec<_>>(),
            ["Jane Austen"]
        );
        assert_eq!(
            info.names(Role::Illustrator).collect::<Vec<_>>(),
            ["Hugh Thomson"]
        );
        assert_eq!(info.gutenberg.as_deref(), Some("1342"));
        assert_eq!(info.isbn, None);
        assert_eq!(info.series.as_deref(), Some("Austen's Novels"));
        assert_eq!(info.series_position.as_deref(), Some("2"));
        assert_eq!(info.cover.as_deref(), Some("OEBPS/images/cover front.jpg"));
    }

    #[test]
    fn dates_keep_only_what_is_known() {
        assert_eq!(
            normalize_date("2007-08-21T04:00:00+00:00").as_deref(),
            Some("2007-08-21")
        );
        assert_eq!(normalize_date("1813").as_deref(), Some("1813"));
        assert_eq!(normalize_date("2001-05").as_deref(), Some("2001-05"));
        assert_eq!(normalize_date("0101-01-01T00:00:00+00:00"), None);
        assert_eq!(normalize_date("unknown"), None);
    }

    #[test]
    fn audiobook_tags_name_the_book_its_people_and_series() {
        let tags: BTreeMap<String, String> = [
            ("album", "The Final Empire"),
            ("title", "Chapter 1"),
            ("album_artist", "Brandon Sanderson"),
            ("artist", "Someone Else"),
            ("composer", "Michael Kramer; Kate Reading"),
            ("genre", "Fantasy/Epic"),
            ("mvnm", "Mistborn"),
            ("mvin", "1"),
            ("asin", "b002uzmlxm"),
            ("date", "2009"),
            ("comment", "<b>Hope</b> rises."),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let info = from_tags(&tags);
        assert_eq!(info.title.as_deref(), Some("The Final Empire"));
        assert_eq!(
            info.names(Role::Author).collect::<Vec<_>>(),
            ["Brandon Sanderson"]
        );
        assert_eq!(
            info.names(Role::Narrator).collect::<Vec<_>>(),
            ["Michael Kramer", "Kate Reading"]
        );
        assert_eq!(info.subjects, ["Fantasy", "Epic"]);
        assert_eq!(info.series.as_deref(), Some("Mistborn"));
        assert_eq!(info.series_position.as_deref(), Some("1"));
        assert_eq!(info.asin.as_deref(), Some("B002UZMLXM"));
        assert_eq!(info.date.as_deref(), Some("2009"));
        assert_eq!(info.description.as_deref(), Some("Hope rises."));
    }

    #[test]
    fn names_split_on_separators_but_not_inside_one() {
        assert_eq!(split_names("Sanderson, Brandon"), ["Sanderson, Brandon"]);
        assert_eq!(
            split_names("Michael Kramer, Kate Reading"),
            ["Michael Kramer", "Kate Reading"]
        );
        assert_eq!(split_names("A B & C D/E F"), ["A B", "C D", "E F"]);
    }

    #[test]
    fn a_sidecar_opf_wins_and_text_files_fill_in() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("metadata.opf"), CALIBRE_OPF).unwrap();
        std::fs::write(dir.path().join("desc.txt"), "From desc.txt").unwrap();
        std::fs::write(dir.path().join("reader.txt"), "Somebody Else\n").unwrap();
        let info = read_sidecars(dir.path());
        assert_eq!(
            info.description.as_deref(),
            Some("Vin & Elend\n\nrule Luthadel.")
        );
        assert_eq!(
            info.names(Role::Narrator).collect::<Vec<_>>(),
            ["Michael Kramer"],
            "the OPF's narrator wins"
        );

        std::fs::remove_file(dir.path().join("metadata.opf")).unwrap();
        let tags = from_tags(
            &[("album", "Tagged"), ("narrator", "Tag Narrator")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        );
        let info = read_sidecars(dir.path()).or(tags);
        assert_eq!(info.title.as_deref(), Some("Tagged"));
        assert_eq!(info.description.as_deref(), Some("From desc.txt"));
        assert_eq!(
            info.names(Role::Narrator).collect::<Vec<_>>(),
            ["Somebody Else"],
            "reader.txt wins over the tags"
        );
    }

    fn epub(entries: &[(&str, &[u8])]) -> tempfile::NamedTempFile {
        let file = tempfile::Builder::new().suffix(".epub").tempfile().unwrap();
        let mut zip = zip::ZipWriter::new(file.reopen().unwrap());
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        file
    }

    #[test]
    fn an_epub_is_read_through_its_container() {
        let container = br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;
        let file = epub(&[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", EPUB3_OPF.as_bytes()),
            ("OEBPS/images/cover front.jpg", b"\xff\xd8\xff\xe0cover"),
        ]);
        let info = read_epub(file.path()).unwrap();
        assert_eq!(info.title.as_deref(), Some("Pride and Prejudice"));
        let cover = info.cover.unwrap();
        assert_eq!(
            read_epub_entry(file.path(), &cover).unwrap(),
            b"\xff\xd8\xff\xe0cover"
        );
    }

    #[test]
    fn a_capped_read_refuses_what_runs_past_its_cap() {
        let big = vec![b'x'; 4096];
        assert!(read_capped(&big[..], 4096).is_ok());
        assert!(read_capped(&big[..], 4095).is_err());
    }
}
