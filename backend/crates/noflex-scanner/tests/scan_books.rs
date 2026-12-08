// SPDX-License-Identifier: AGPL-3.0-only
//
// Audiobook and ebook libraries, scanned from real files: audio the dev
// shell's ffmpeg encodes into the test's folder, and EPUBs zipped here.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

use noflex_core::{ImageKind, TagTarget, WorkKind};
use noflex_scanner::{BOOK_COVER_DIR, FilesystemScanner, ScanSummary};
use noflex_storage::{
    domain::{ChaptersSource, Edition, ImageSource, ImageTarget, LibraryKind, MediaFile, Work},
    query::ListWorksQuery,
};
use noflex_transcoder::probe::ProbeReport;

mod common;

/// Encode `seconds` of tone at `path` with `tags`, and `chapters` (start
/// and end in ms, title) when given. `path`'s extension picks the format.
fn encode(path: &Path, seconds: u32, tags: &[(&str, &str)], chapters: &[(u32, u32, &str)]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(["-f", "lavfi", "-i", &format!("sine=f=440:d={seconds}")]);
    if !chapters.is_empty() {
        let mut meta = String::from(";FFMETADATA1\n");
        for (start, end, title) in chapters {
            meta.push_str(&format!(
                "[CHAPTER]\nTIMEBASE=1/1000\nSTART={start}\nEND={end}\ntitle={title}\n"
            ));
        }
        let meta_path = path.with_extension("ffmeta");
        std::fs::write(&meta_path, meta).unwrap();
        cmd.arg("-i")
            .arg(&meta_path)
            .args(["-map", "0", "-map_chapters", "1"]);
    }
    for (key, value) in tags {
        cmd.args(["-metadata", &format!("{key}={value}")]);
    }
    let ext = path.extension().unwrap().to_str().unwrap();
    match ext {
        "mp3" => cmd.args(["-c:a", "libmp3lame", "-b:a", "32k"]),
        _ => cmd.args([
            "-c:a",
            "aac",
            "-b:a",
            "32k",
            "-movflags",
            "use_metadata_tags",
            "-f",
            "mp4",
        ]),
    };
    let status = cmd.arg(path).status().expect("ffmpeg runs");
    assert!(status.success(), "ffmpeg encoded {path:?}");
    let _ = std::fs::remove_file(path.with_extension("ffmeta"));
}

/// A one-pixel JPEG's first bytes are all the scanner checks.
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00cover";

fn epub(path: &Path, opf: &str, cover: Option<&[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    let mut add = |name: &str, bytes: &[u8]| {
        zip.start_file(name, options).unwrap();
        zip.write_all(bytes).unwrap();
    };
    add("mimetype", b"application/epub+zip");
    add(
        "META-INF/container.xml",
        br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OPS/package.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
    );
    add("OPS/package.opf", opf.as_bytes());
    if let Some(cover) = cover {
        add("OPS/cover.jpg", cover);
    }
    zip.finish().unwrap();
}

fn opf(title: &str, author: &str, extra: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>{title}</dc:title>
    <dc:creator opf:role="aut">{author}</dc:creator>
    <dc:language>en</dc:language>
    {extra}
  </metadata>
  <manifest><item id="cover" href="cover.jpg" media-type="image/jpeg"/></manifest>
</package>"#
    )
}

async fn works(h: &common::Harness, kind: WorkKind) -> Vec<Work> {
    let mut works = h
        .storage
        .list_works(&ListWorksQuery {
            library: Some(h.library_id),
            kinds: vec![kind],
            recursive: true,
            limit: 100,
            ..Default::default()
        })
        .await
        .unwrap()
        .items;
    works.sort_by(|a, b| a.title.cmp(&b.title));
    works
}

async fn edition_files(h: &common::Harness, edition: &Edition) -> Vec<MediaFile> {
    let mut files = h.storage.media_files_for_edition(edition.id).await.unwrap();
    files.sort_by_key(|f| f.part_index);
    files
}

fn file_name(file: &MediaFile) -> String {
    let path = PathBuf::from(&file.path);
    let parent = path
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy();
    format!("{parent}/{}", path.file_name().unwrap().to_string_lossy())
}

fn duration(file: &MediaFile) -> i64 {
    serde_json::from_value::<ProbeReport>(file.probe.0.clone())
        .unwrap()
        .duration_ms
        .unwrap() as i64
}

async fn tag_names(h: &common::Harness, work: &Work, namespace: &str) -> Vec<(String, String)> {
    let mut names: Vec<_> = h
        .storage
        .tag_assignments_for_target(TagTarget::Work(work.id))
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.tag.namespace == namespace)
        .map(|a| (a.tag.display, a.metadata.0.to_string()))
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn an_audiobooks_parts_play_in_order_with_their_chapters_end_to_end() {
    let h = common::build(LibraryKind::Audiobooks).await;
    let book = h
        .lib_root
        .join("Brandon Sanderson/Mistborn/02 - The Well of Ascension");
    let tags = |track: &str, disc: &str, title: &str| {
        vec![
            ("album", "The Well of Ascension"),
            ("album_artist", "Brandon Sanderson"),
            ("composer", "Michael Kramer"),
            ("genre", "Fantasy"),
            ("track", track),
            ("disc", disc),
            ("title", title),
        ]
        .into_iter()
        .map(|(k, v)| (k, v.to_string()))
        .collect::<Vec<_>>()
    };
    let encode_part = |path: &str, seconds, tags: Vec<(&str, String)>| {
        let tags: Vec<(&str, &str)> = tags.iter().map(|(k, v)| (*k, v.as_str())).collect();
        encode(&book.join(path), seconds, &tags, &[]);
    };
    // The names sort against the tags: the tags win.
    encode_part("CD1/b.mp3", 2, tags("1", "1", "Prologue"));
    encode_part("CD1/a.mp3", 1, tags("2", "1", "Chapter One"));
    encode_part("CD2/a.mp3", 1, tags("1", "2", "Chapter Two"));
    std::fs::write(book.join("cover.jpg"), JPEG).unwrap();

    let scanner = FilesystemScanner::new(h.storage.clone());
    let summary = scanner.scan_library(h.library_id).await.expect("scan");
    assert_eq!(
        summary,
        ScanSummary {
            added: 3,
            ..Default::default()
        }
    );

    let found = works(&h, WorkKind::AudioBook).await;
    assert_eq!(found.len(), 1, "one book, however many discs");
    let work = &found[0];
    assert_eq!(work.title, "The Well of Ascension");
    let editions = h.storage.editions_for_work(work.id).await.unwrap();
    assert_eq!(editions.len(), 1);
    let edition = &editions[0];
    assert_eq!(edition.name, "Default");
    let files = edition_files(&h, edition).await;
    assert_eq!(
        files.iter().map(file_name).collect::<Vec<_>>(),
        ["CD1/b.mp3", "CD1/a.mp3", "CD2/a.mp3"]
    );
    let total: i64 = files.iter().map(duration).sum();
    assert_eq!(
        edition.runtime_ms,
        Some(total),
        "the runtime is every part's"
    );
    let first = duration(&files[0]);
    let second = duration(&files[1]);
    let chapters: Vec<_> = edition
        .chapters
        .iter()
        .map(|c| (c.position_ms, c.title.clone().unwrap_or_default()))
        .collect();
    assert_eq!(
        chapters,
        [
            (0, "Prologue".to_string()),
            (first, "Chapter One".into()),
            (first + second, "Chapter Two".into()),
        ]
    );
    assert_eq!(edition.chapters_source, ChaptersSource::File);

    assert_eq!(
        tag_names(&h, work, "person").await,
        [
            (
                "Brandon Sanderson".to_string(),
                r#"{"credits":[{"role":"Author"}],"order":0}"#.to_string()
            ),
            (
                "Michael Kramer".to_string(),
                r#"{"credits":[{"role":"Narrator"}],"order":1}"#.to_string()
            ),
        ]
    );
    assert_eq!(
        tag_names(&h, work, "series").await,
        [("Mistborn".to_string(), r#"{"position":"2"}"#.to_string())],
        "the series comes from the folders when the tags don't say"
    );
    let book_details = h.storage.edition_book(edition.id).await.unwrap().unwrap();
    assert_eq!(book_details.format.as_deref(), Some("mp3"));

    let images = h
        .storage
        .list_work_images_for_library(h.library_id)
        .await
        .unwrap();
    assert!(images.iter().any(|i| i.target == ImageTarget::Work(work.id)
        && i.kind == ImageKind::Primary
        && i.path.ends_with("cover.jpg")));

    assert_eq!(
        scanner.scan_library(h.library_id).await.expect("rescan"),
        ScanSummary::default(),
        "an unchanged book is left alone"
    );

    common::unlink(
        &h.lib_root,
        "Brandon Sanderson/Mistborn/02 - The Well of Ascension/CD2/a.mp3",
    );
    let summary = scanner.scan_library(h.library_id).await.expect("rescan");
    assert_eq!(summary.removed, 1);
    let edition = h.storage.get_edition(edition.id).await.unwrap().unwrap();
    assert_eq!(edition.runtime_ms, Some(first + second));
    assert_eq!(edition.chapters.len(), 2);
}

#[tokio::test]
async fn a_one_file_audiobook_keeps_its_chapters_and_a_sidecar_opf_wins() {
    let h = common::build(LibraryKind::Audiobooks).await;
    let book = h.lib_root.join("Andy Weir/Project Hail Mary");
    encode(
        &book.join("Project Hail Mary.m4b"),
        3,
        &[
            ("album", "Tagged Title"),
            ("artist", "Andy Weir"),
            ("composer", "Ray Porter"),
            ("asin", "B08G9PRS1K"),
        ],
        &[(0, 1000, "Opening Credits"), (1000, 3000, "Chapter 1")],
    );
    std::fs::write(
        book.join("metadata.opf"),
        opf(
            "Project Hail Mary",
            "Andy Weir",
            r#"<dc:identifier opf:scheme="ISBN">9780593135204</dc:identifier>
               <dc:publisher>Audible Studios</dc:publisher>
               <dc:description>A lone astronaut.</dc:description>"#,
        ),
    )
    .unwrap();

    let scanner = FilesystemScanner::new(h.storage.clone());
    scanner.scan_library(h.library_id).await.expect("scan");
    let found = works(&h, WorkKind::AudioBook).await;
    assert_eq!(found.len(), 1);
    let work = &found[0];
    assert_eq!(
        work.title, "Project Hail Mary",
        "the OPF wins over the tags"
    );
    assert_eq!(work.overview.as_deref(), Some("A lone astronaut."));
    assert!(work.awaits_identification(), "its own ids are no match");
    let ids: Vec<_> = work
        .external_ids
        .iter()
        .map(|id| (id.namespace.as_str(), id.value.as_str()))
        .collect();
    assert_eq!(ids, [("isbn", "9780593135204"), ("asin", "B08G9PRS1K")]);
    let edition = &h.storage.editions_for_work(work.id).await.unwrap()[0];
    let chapters: Vec<_> = edition
        .chapters
        .iter()
        .map(|c| (c.position_ms, c.title.clone().unwrap_or_default()))
        .collect();
    assert_eq!(
        chapters,
        [
            (0, "Opening Credits".to_string()),
            (1000, "Chapter 1".into())
        ]
    );
    let details = h.storage.edition_book(edition.id).await.unwrap().unwrap();
    assert_eq!(details.publisher.as_deref(), Some("Audible Studios"));
    assert_eq!(details.format.as_deref(), Some("m4b"));
    assert_eq!(
        tag_names(&h, work, "person")
            .await
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        ["Andy Weir", "Ray Porter"],
        "the OPF names no narrator, so the tags' stands"
    );
}

#[tokio::test]
async fn recordings_by_different_narrators_are_editions_of_one_book() {
    let h = common::build(LibraryKind::Audiobooks).await;
    let book = h.lib_root.join("Tolkien/The Hobbit");
    encode(
        &book.join("The Hobbit (Inglis).m4b"),
        1,
        &[("album", "The Hobbit"), ("composer", "Rob Inglis")],
        &[],
    );
    encode(
        &book.join("The Hobbit (Serkis).m4b"),
        2,
        &[("album", "The Hobbit"), ("composer", "Andy Serkis")],
        &[],
    );
    FilesystemScanner::new(h.storage.clone())
        .scan_library(h.library_id)
        .await
        .expect("scan");
    let found = works(&h, WorkKind::AudioBook).await;
    assert_eq!(found.len(), 1);
    let names: Vec<_> = h
        .storage
        .editions_for_work(found[0].id)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["Andy Serkis", "Rob Inglis"]);
}

#[tokio::test]
async fn an_ebooks_formats_are_one_edition_and_calibres_opf_wins() {
    let h = common::build(LibraryKind::Books).await;
    let images = tempfile::tempdir().unwrap();
    let calibre = h.lib_root.join("Jane Austen/Pride and Prejudice (12)");
    epub(
        &calibre.join("Pride and Prejudice - Jane Austen.epub"),
        &opf(
            "Pride &amp; Prejudice (embedded)",
            "Jane Austen",
            r#"<dc:identifier>http://www.gutenberg.org/ebooks/1342</dc:identifier>
               <meta name="cover" content="cover"/>"#,
        ),
        Some(JPEG),
    );
    std::fs::write(
        calibre.join("Pride and Prejudice - Jane Austen.pdf"),
        b"%PDF-1.4\n",
    )
    .unwrap();
    std::fs::write(
        calibre.join("metadata.opf"),
        opf(
            "Pride and Prejudice",
            "Jane Austen",
            r#"<meta name="calibre:series" content="Austen Novels"/>
               <meta name="calibre:series_index" content="2.0"/>
               <dc:subject>Romance</dc:subject>"#,
        ),
    )
    .unwrap();
    epub(
        &h.lib_root.join("Frankenstein.epub"),
        &opf(
            "Frankenstein; or, The Modern Prometheus",
            "Mary Shelley",
            "",
        ),
        None,
    );

    let scanner = FilesystemScanner::new(h.storage.clone()).with_image_dir(images.path().into());
    let summary = scanner.scan_library(h.library_id).await.expect("scan");
    assert_eq!(
        summary,
        ScanSummary {
            added: 3,
            ..Default::default()
        }
    );
    let found = works(&h, WorkKind::Book).await;
    let titles: Vec<_> = found.iter().map(|w| w.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Frankenstein; or, The Modern Prometheus",
            "Pride and Prejudice"
        ]
    );
    let pride = &found[1];
    assert!(
        pride
            .external_ids
            .iter()
            .any(|id| id.is("gutenberg") && id.value == "1342"),
        "the EPUB's identifier stands where the OPF has none"
    );
    let editions = h.storage.editions_for_work(pride.id).await.unwrap();
    assert_eq!(editions.len(), 1);
    let files = edition_files(&h, &editions[0]).await;
    let mut containers: Vec<_> = files.iter().filter_map(|f| f.container.clone()).collect();
    containers.sort();
    assert_eq!(containers, ["epub", "pdf"]);
    assert!(files.iter().all(|f| f.probe.0 == serde_json::json!({})));
    assert_eq!(editions[0].runtime_ms, None);
    let details = h
        .storage
        .edition_book(editions[0].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(details.format.as_deref(), Some("epub"));
    assert_eq!(details.language.as_deref(), Some("en"));
    assert_eq!(
        tag_names(&h, pride, "series").await,
        [(
            "Austen Novels".to_string(),
            r#"{"position":"2"}"#.to_string()
        )]
    );
    assert_eq!(
        tag_names(&h, pride, "genre").await,
        [("Romance".to_string(), "{}".to_string())]
    );

    let covers: Vec<_> = h
        .storage
        .list_work_images_for_library(h.library_id)
        .await
        .unwrap()
        .into_iter()
        .filter(|i| i.source == ImageSource::Local && i.kind == ImageKind::Primary)
        .collect();
    assert_eq!(covers.len(), 1, "only the EPUB with a cover has one");
    assert_eq!(covers[0].target, ImageTarget::Work(pride.id));
    assert!(Path::new(&covers[0].path).starts_with(images.path().join(BOOK_COVER_DIR)));
    assert_eq!(std::fs::read(&covers[0].path).unwrap(), JPEG);

    // A cover put beside the book takes over from the one inside it.
    std::fs::write(calibre.join("cover.jpg"), JPEG).unwrap();
    scanner.scan_library(h.library_id).await.expect("rescan");
    let cover = h
        .storage
        .list_work_images_for_library(h.library_id)
        .await
        .unwrap()
        .into_iter()
        .find(|i| i.target == ImageTarget::Work(pride.id) && i.kind == ImageKind::Primary)
        .unwrap();
    assert_eq!(Path::new(&cover.path), calibre.join("cover.jpg"));
}

/// A classic PDF whose information dictionary is `info`.
fn pdf_with_info(path: &Path, info: &str) {
    let mut out = b"%PDF-1.4\n".to_vec();
    let catalog = out.len();
    out.extend(b"1 0 obj\n<< /Type /Catalog >>\nendobj\n");
    let info_at = out.len();
    out.extend(format!("2 0 obj\n{info}\nendobj\n").as_bytes());
    let xref = out.len();
    out.extend(
        format!(
            "xref\n0 3\n0000000000 65535 f \n{catalog:010} 00000 n \n{info_at:010} 00000 n \n\
             trailer\n<< /Size 3 /Root 1 0 R /Info 2 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .as_bytes(),
    );
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, out).unwrap();
}

#[tokio::test]
async fn comics_and_pdfs_are_named_by_what_they_carry() {
    let h = common::build(LibraryKind::Books).await;
    let cbz = h.lib_root.join("saga-001.cbz");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&cbz).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("ComicInfo.xml", options).unwrap();
    zip.write_all(
        br#"<ComicInfo><Title>Chapter One</Title><Series>Saga</Series><Number>1</Number>
            <Writer>Brian K. Vaughan</Writer><GTIN>978-1-60706-601-9</GTIN></ComicInfo>"#,
    )
    .unwrap();
    zip.start_file("001.jpg", options).unwrap();
    zip.write_all(JPEG).unwrap();
    zip.finish().unwrap();
    pdf_with_info(
        &h.lib_root.join("scan_0042.pdf"),
        "<< /Title (Notes on the Analytical Engine) /Author (Ada Lovelace) >>",
    );
    pdf_with_info(
        &h.lib_root.join("The Difference Engine.pdf"),
        "<< /Title (Microsoft Word - draft3.docx) /Author (Administrator) >>",
    );

    FilesystemScanner::new(h.storage.clone())
        .scan_library(h.library_id)
        .await
        .expect("scan");
    let found = works(&h, WorkKind::Book).await;
    let titles: Vec<_> = found.iter().map(|w| w.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Chapter One",
            "Notes on the Analytical Engine",
            "The Difference Engine"
        ],
        "a PDF whose metadata is a tool's leftover keeps its file name"
    );
    let comic = &found[0];
    assert_eq!(
        tag_names(&h, comic, "series").await,
        [("Saga".to_string(), r#"{"position":"1"}"#.to_string())]
    );
    assert!(
        comic
            .external_ids
            .iter()
            .any(|id| id.is("isbn") && id.value == "9781607066019")
    );
    let people: Vec<_> = tag_names(&h, &found[1], "person")
        .await
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(people, ["Ada Lovelace"]);
    assert!(tag_names(&h, &found[2], "person").await.is_empty());
}

#[tokio::test]
async fn a_mixed_library_takes_only_unmistakable_books() {
    let h = common::build(LibraryKind::Mixed).await;
    epub(
        &h.lib_root.join("Books/Dune.epub"),
        &opf("Dune", "Frank Herbert", ""),
        None,
    );
    common::touch(&h.lib_root, "Films/Heat (1995)/Heat (1995).mkv", b"film");
    common::touch(&h.lib_root, "Films/Heat (1995)/script.pdf", b"%PDF");
    FilesystemScanner::new(h.storage.clone())
        .scan_library(h.library_id)
        .await
        .expect("scan");
    assert_eq!(works(&h, WorkKind::Book).await.len(), 1);
    assert_eq!(works(&h, WorkKind::Movie).await.len(), 1);
}
