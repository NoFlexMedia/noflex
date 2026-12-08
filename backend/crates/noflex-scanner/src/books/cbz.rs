// SPDX-License-Identifier: AGPL-3.0-only
//
// What a comic book archive says about itself: the `ComicInfo.xml` that
// ComicRack, Mylar and Komga write into a CBZ.

use std::{fs::File, io, path::Path};

use quick_xml::{Reader, escape::resolve_xml_entity, events::Event};

use super::{
    BookInfo, Role, normalize_date, plain_text, read_capped, series_position, split_names,
};

/// The most of `ComicInfo.xml` read; a long summary runs to a few
/// kilobytes.
const MAX_COMIC_INFO_BYTES: u64 = 1024 * 1024;

/// What the `ComicInfo.xml` in the CBZ at `path` says. An archive without
/// one says nothing.
///
/// # Errors
///
/// Fails when the file isn't a readable zip, or its `ComicInfo.xml` is
/// larger than allowed.
pub(crate) fn read_cbz(path: &Path) -> io::Result<BookInfo> {
    let mut zip = zip::ZipArchive::new(File::open(path)?).map_err(io::Error::other)?;
    // Most archives keep it at the top; some tools put it in the folder
    // that holds the pages.
    let name = zip
        .file_names()
        // A name that can't be read can't be ComicInfo's.
        .filter_map(Result::ok)
        .filter(|name| {
            name.rsplit('/')
                .next()
                .is_some_and(|file| file.eq_ignore_ascii_case("comicinfo.xml"))
        })
        .min_by_key(|name| name.matches('/').count())
        .map(|name| name.into_owned());
    let Some(name) = name else {
        return Ok(BookInfo::default());
    };
    let xml = read_capped(
        zip.by_name(&name).map_err(io::Error::other)?,
        MAX_COMIC_INFO_BYTES,
    )?;
    Ok(parse_comic_info(&xml))
}

/// What a `ComicInfo.xml` says: its root's child elements, by name.
pub(crate) fn parse_comic_info(xml: &[u8]) -> BookInfo {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut depth = 0usize;
    let mut open: Option<(String, String)> = None;
    // What was read before a fault still says something.
    while let Ok(event) = reader.read_event_into(&mut buf) {
        match event {
            Event::Start(e) => {
                depth += 1;
                // Depth 2 is a field of the `ComicInfo` root; deeper
                // elements (`Pages`) are no field.
                open = (depth == 2).then(|| (e.local_name().as_ref().to_string(), String::new()));
            }
            Event::End(_) => {
                if depth == 2
                    && let Some(field) = open.take()
                {
                    fields.push(field);
                }
                depth = depth.saturating_sub(1);
            }
            Event::Text(e) => {
                if let Some((_, text)) = &mut open {
                    text.push_str(&e);
                }
            }
            Event::CData(e) => {
                if let Some((_, text)) = &mut open {
                    text.push_str(&e);
                }
            }
            Event::GeneralRef(e) => {
                if let Some((_, text)) = &mut open {
                    match e.resolve_char_ref() {
                        Ok(Some(c)) => text.push(c),
                        _ => {
                            if let Some(entity) = resolve_xml_entity(&e) {
                                text.push_str(entity);
                            }
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    let field = |name: &str| {
        fields
            .iter()
            .find(|(key, value)| key.eq_ignore_ascii_case(name) && !value.trim().is_empty())
            .map(|(_, value)| value.trim())
    };
    let mut info = BookInfo {
        title: field("Title").map(str::to_string),
        publisher: field("Publisher").map(str::to_string),
        description: field("Summary").and_then(plain_text),
        language: field("LanguageISO").and_then(noflex_core::text::iso639_1),
        isbn: field("GTIN").and_then(noflex_core::text::isbn13),
        series: field("Series").map(str::to_string),
        ..Default::default()
    };
    if info.series.is_some() {
        // An issue's number places it; a collected volume without one is
        // placed by its volume.
        info.series_position = field("Number")
            .or_else(|| field("Volume"))
            .map(series_position);
    }
    if let Some(year) = field("Year").and_then(|y| y.parse::<u16>().ok()) {
        let month = field("Month")
            .and_then(|m| m.parse::<u8>().ok())
            .filter(|m| (1..=12).contains(m));
        let day = field("Day")
            .and_then(|d| d.parse::<u8>().ok())
            .filter(|d| (1..=31).contains(d));
        let date = match (month, day) {
            (Some(month), Some(day)) => format!("{year:04}-{month:02}-{day:02}"),
            (Some(month), None) => format!("{year:04}-{month:02}"),
            _ => format!("{year:04}"),
        };
        info.date = normalize_date(&date);
    }
    for (field_name, role) in [("Writer", Role::Author), ("Penciller", Role::Illustrator)] {
        for name in field(field_name).map(split_names).unwrap_or_default() {
            info.credit(role, &name);
        }
    }
    if let Some(genres) = field("Genre") {
        info.subjects = genres
            .split([',', ';'])
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(str::to_string)
            .collect();
    }
    // A link names the book only where it's a Gutenberg page; a shop's or
    // a wiki's says nothing a provider could match.
    if let Some(web) = field("Web").filter(|web| web.contains("gutenberg.org/")) {
        info.identify(None, web);
    }
    info
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const COMIC_INFO: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<ComicInfo xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Title>Chapter One</Title>
  <Series>Saga</Series>
  <Number>1</Number>
  <Volume>2012</Volume>
  <Summary>&lt;p&gt;When two soldiers &amp;amp; lovers&lt;/p&gt;</Summary>
  <Year>2012</Year>
  <Month>3</Month>
  <Day>14</Day>
  <Writer>Brian K. Vaughan</Writer>
  <Penciller>Fiona Staples</Penciller>
  <Publisher>Image</Publisher>
  <Genre>Science Fiction, Fantasy</Genre>
  <LanguageISO>en</LanguageISO>
  <GTIN>978-1-60706-601-9</GTIN>
  <Web>https://example.com/saga-1</Web>
  <Pages><Page Image="0" Type="FrontCover"><Title>ignored</Title></Page></Pages>
</ComicInfo>"#;

    #[test]
    fn comic_info_names_the_issue_its_series_and_people() {
        let info = parse_comic_info(COMIC_INFO.as_bytes());
        assert_eq!(info.title.as_deref(), Some("Chapter One"));
        assert_eq!(info.series.as_deref(), Some("Saga"));
        assert_eq!(info.series_position.as_deref(), Some("1"));
        assert_eq!(
            info.description.as_deref(),
            Some("When two soldiers & lovers")
        );
        assert_eq!(info.date.as_deref(), Some("2012-03-14"));
        assert_eq!(
            info.names(Role::Author).collect::<Vec<_>>(),
            ["Brian K. Vaughan"]
        );
        assert_eq!(
            info.names(Role::Illustrator).collect::<Vec<_>>(),
            ["Fiona Staples"]
        );
        assert_eq!(info.publisher.as_deref(), Some("Image"));
        assert_eq!(info.subjects, ["Science Fiction", "Fantasy"]);
        assert_eq!(info.language.as_deref(), Some("en"));
        assert_eq!(info.isbn.as_deref(), Some("9781607066019"));
        assert_eq!(info.gutenberg, None);
    }

    #[test]
    fn a_volume_places_a_book_without_a_number() {
        let info = parse_comic_info(
            b"<ComicInfo><Series>Berserk</Series><Volume>3</Volume><Year>junk</Year></ComicInfo>",
        );
        assert_eq!(info.series_position.as_deref(), Some("3"));
        assert_eq!(info.date, None);
        assert_eq!(info.title, None, "a missing title is left to the names");
    }

    #[test]
    fn a_cbz_is_read_for_its_comic_info() {
        let file = tempfile::Builder::new().suffix(".cbz").tempfile().unwrap();
        let mut zip = zip::ZipWriter::new(file.reopen().unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("Saga 001/001.jpg", options).unwrap();
        zip.write_all(b"\xff\xd8\xff").unwrap();
        zip.start_file("Saga 001/comicinfo.XML", options).unwrap();
        zip.write_all(COMIC_INFO.as_bytes()).unwrap();
        zip.finish().unwrap();
        let info = read_cbz(file.path()).unwrap();
        assert_eq!(info.series.as_deref(), Some("Saga"));

        let empty = tempfile::Builder::new().suffix(".cbz").tempfile().unwrap();
        let mut zip = zip::ZipWriter::new(empty.reopen().unwrap());
        zip.start_file("001.jpg", options).unwrap();
        zip.finish().unwrap();
        assert_eq!(read_cbz(empty.path()).unwrap(), BookInfo::default());
    }

    #[test]
    fn broken_xml_keeps_what_came_before() {
        let info = parse_comic_info(b"<ComicInfo><Series>Saga</Series><Title>Un");
        assert_eq!(info.series.as_deref(), Some("Saga"));
    }
}
