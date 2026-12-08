// SPDX-License-Identifier: AGPL-3.0-only
//
// Which files make up which book, from where they sit. Pure: paths in,
// groups out.
//
// An audiobook is a folder: `Author/Title/…`, `Author/Series/N - Title/…`
// or `Title/…`, with `Disc 1/`, `CD2/` folders inside it holding parts of
// the same book. A file loose at a library's root is a book of its own, and
// so is each `.m4b` in a folder of `.m4b`s with different names
// (`Author/Elantris.m4b`, `Author/Warbreaker.m4b`), as that format holds a
// whole book in one file.
//
// An ebook is the files of one name in one folder: Calibre keeps
// `Author/Title (12)/Title - Author.epub` beside the `.pdf` of the same
// book, and those are formats of one edition.

use std::{
    cmp::Ordering,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use noflex_core::{LibraryId, WorkKind};
use regex::Regex;

use crate::parser::slugify;

/// Audio a book is read in.
pub const AUDIOBOOK_EXTS: &[&str] = &["m4b", "m4a", "mp3", "flac", "ogg", "opus", "aac", "wma"];
/// An ebook's formats, best first: what an edition's `format` names.
pub const EBOOK_EXTS: &[&str] = &["epub", "azw3", "mobi", "pdf", "cbz", "cbr"];
/// What only a book is, so a mixed library can take them for books.
pub const UNAMBIGUOUS_BOOK_EXTS: &[&str] = &["m4b", "epub", "azw3", "mobi"];

/// One book's files as they sit, before anything in them is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BookGroup {
    /// The book's scan key: stable while its files stay where they are.
    pub key: String,
    pub kind: WorkKind,
    /// The folder that is this book alone, whose sidecars and artwork are
    /// its own; `None` for a book sharing its folder with others.
    pub dir: Option<PathBuf>,
    /// The folder the files sit in (or their disc folders' parent), for
    /// artwork named after a file.
    pub parent: PathBuf,
    pub title: String,
    pub author: Option<String>,
    pub series: Option<String>,
    pub series_position: Option<String>,
    /// A narrator named in the folder, `Title {Narrator}` as Audiobookshelf
    /// writes it.
    pub narrator: Option<String>,
    pub year: Option<i32>,
    /// In the order the parts play, as far as their paths tell: by disc
    /// folder, then by name, with numbers compared as numbers.
    pub files: Vec<PathBuf>,
}

/// `path`'s extension, lower-case.
pub(crate) fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// Whether `path` is one of `exts`.
pub(crate) fn has_ext(path: &Path, exts: &[&str]) -> bool {
    exts.contains(&extension(path).as_str())
}

/// The disc number a folder's name gives (`Disc 1`, `CD2`, `Disk 01`,
/// `Part 3`), when that's all it says.
pub(crate) fn disc_folder(name: &str) -> Option<u32> {
    static RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"(?i)^\s*(?:disc|disk|cd|part|pt)\s*[._-]?\s*(\d{1,3})\s*$").ok()
    });
    RE.as_ref()?.captures(name)?.get(1)?.as_str().parse().ok()
}

/// Group `files` (all of one library root's, in walk order) into books, in
/// the order their first files were walked. Files outside `roots` are
/// left out.
pub(crate) fn group_books(
    files: &[PathBuf],
    roots: &[PathBuf],
    library: LibraryId,
) -> Vec<BookGroup> {
    let lib = library.into_uuid();
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, BookGroup> = HashMap::new();
    // Each folder's audio, split from its ebooks, to decide whether its
    // `.m4b`s are one book or several.
    let mut audio_by_dir: HashMap<PathBuf, Vec<&PathBuf>> = HashMap::new();
    for file in files {
        if has_ext(file, AUDIOBOOK_EXTS)
            && let Some(dir) = audiobook_dir(file, roots)
        {
            audio_by_dir.entry(dir).or_default().push(file);
        }
    }
    let split_dirs: Vec<&PathBuf> = audio_by_dir
        .iter()
        .filter(|(dir, files)| !is_root(dir, roots) && holds_several_books(files))
        .map(|(dir, _)| dir)
        .collect();
    let mut ebook_stems: HashMap<PathBuf, Vec<String>> = HashMap::new();
    for file in files.iter().filter(|f| has_ext(f, EBOOK_EXTS)) {
        if let (Some(parent), Some(stem)) = (file.parent(), stem_key(file)) {
            let stems = ebook_stems.entry(parent.to_path_buf()).or_default();
            if !stems.contains(&stem) {
                stems.push(stem);
            }
        }
    }

    for file in files {
        let Some(root) = roots
            .iter()
            .filter(|r| file.starts_with(r))
            .max_by_key(|r| r.as_os_str().len())
        else {
            continue;
        };
        let group = if has_ext(file, AUDIOBOOK_EXTS) {
            let Some(dir) = audiobook_dir(file, roots) else {
                continue;
            };
            if is_root(&dir, roots) || split_dirs.contains(&&dir) {
                single_file_book(file, root, &dir, WorkKind::AudioBook, false, lib)
            } else {
                folder_book(&dir, root, lib)
            }
        } else if has_ext(file, EBOOK_EXTS) {
            let Some(parent) = file.parent() else {
                continue;
            };
            let own = !is_root(parent, roots)
                && ebook_stems
                    .get(parent)
                    .is_some_and(|stems| stems.len() == 1);
            single_file_book(file, root, parent, WorkKind::Book, own, lib)
        } else {
            continue;
        };
        let Some(group) = group else {
            continue;
        };
        match groups.get_mut(&group.key) {
            Some(existing) => existing.files.push(file.clone()),
            None => {
                order.push(group.key.clone());
                groups.insert(
                    group.key.clone(),
                    BookGroup {
                        files: vec![file.clone()],
                        ..group
                    },
                );
            }
        }
    }
    order
        .into_iter()
        .filter_map(|key| groups.remove(&key))
        .map(|mut group| {
            let parent = group.parent.clone();
            group
                .files
                .sort_by(|a, b| natural_cmp(&relative(a, &parent), &relative(b, &parent)));
            group
        })
        .collect()
}

fn is_root(dir: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| r == dir)
}

fn relative(path: &Path, base: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// The folder an audiobook file's book is: its own, or the one above its
/// disc folders. `None` outside every root.
fn audiobook_dir(file: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let mut dir = file.parent()?.to_path_buf();
    while !is_root(&dir, roots)
        && dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| disc_folder(n).is_some())
    {
        dir = dir.parent()?.to_path_buf();
    }
    roots.iter().any(|r| dir.starts_with(r)).then_some(dir)
}

/// Whether a folder's audio is several books: two or more `.m4b`s, nothing
/// else, whose names differ once numbers, part words and brackets are set
/// aside. `Part 1.m4b` and `Part 2.m4b` are one book's parts; `The Hobbit
/// (Inglis).m4b` and `The Hobbit (Serkis).m4b` one book's recordings.
fn holds_several_books(files: &[&PathBuf]) -> bool {
    if files.len() < 2 || !files.iter().all(|f| extension(f) == "m4b") {
        return false;
    }
    let mut names: Vec<String> = files
        .iter()
        .filter_map(|f| f.file_stem()?.to_str())
        .map(|stem| {
            let stem = strip_brackets(stem).to_lowercase();
            stem.split(|c: char| !c.is_alphanumeric())
                .filter(|word| {
                    !word.is_empty()
                        && !word.bytes().all(|b| b.is_ascii_digit())
                        && !matches!(
                            *word,
                            "part" | "pt" | "disc" | "disk" | "cd" | "chapter" | "track"
                        )
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let count = names.len();
    names.sort();
    names.dedup();
    names.len() == count && names.iter().all(|n| !n.is_empty())
}

/// `name` without its `(…)`, `[…]` and `{…}` parts.
fn strip_brackets(name: &str) -> String {
    static RE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"\s*(?:\([^)]*\)|\[[^\]]*\]|\{[^}]*\})").ok());
    match RE.as_ref() {
        Some(re) => re.replace_all(name, "").trim().to_string(),
        None => name.trim().to_string(),
    }
}

/// The name a file's book is grouped by within its folder.
fn stem_key(file: &Path) -> Option<String> {
    Some(file.file_stem()?.to_str()?.trim().to_lowercase())
}

/// A book that is one file's name, keyed by its folder and name. `own`
/// when nothing else is in `parent`, which is then the book's folder.
fn single_file_book(
    file: &Path,
    root: &Path,
    parent: &Path,
    kind: WorkKind,
    own: bool,
    lib: uuid::Uuid,
) -> Option<BookGroup> {
    let stem = file.file_stem()?.to_str()?;
    let folder = parent.strip_prefix(root).ok()?;
    let dirs: Vec<String> = folder
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .map(tidy)
        .collect();
    let prefix = match kind {
        WorkKind::Book => "fs:book",
        _ => "fs:audiobook",
    };
    let key = format!(
        "{prefix}:{lib}:{}:{}",
        slugify(&folder.to_string_lossy()),
        slugify(stem)
    );
    let mut title = Name::parse(stem);
    // A Calibre folder (`Author/Title (12)/`) names the book better than its
    // file, which ends in the author.
    let mut author = dirs.first().cloned();
    if own && dirs.len() >= 2 {
        let calibre = calibre_folder(&dirs[dirs.len() - 1]);
        title = Name::parse(&calibre);
        author = Some(dirs[dirs.len() - 2].clone());
    } else if let Some(author) = &author {
        title.title = drop_author(&title.title, author);
    }
    Some(BookGroup {
        key,
        kind,
        dir: own.then(|| parent.to_path_buf()),
        parent: parent.to_path_buf(),
        title: title.title,
        author,
        series: None,
        series_position: None,
        narrator: title.narrator,
        year: title.year,
        files: Vec::new(),
    })
}

/// An audiobook that is a folder, keyed by it.
fn folder_book(dir: &Path, root: &Path, lib: uuid::Uuid) -> Option<BookGroup> {
    let folder = dir.strip_prefix(root).ok()?;
    let dirs: Vec<String> = folder
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .map(tidy)
        .collect();
    let name = Name::parse(dirs.last()?);
    let author = (dirs.len() >= 2).then(|| dirs[0].clone());
    let series = (dirs.len() >= 3).then(|| dirs[dirs.len() - 2].clone());
    Some(BookGroup {
        key: format!("fs:audiobook:{lib}:{}", slugify(&folder.to_string_lossy())),
        kind: WorkKind::AudioBook,
        dir: Some(dir.to_path_buf()),
        parent: dir.to_path_buf(),
        title: name.title,
        author,
        series_position: series.as_ref().and(name.position),
        series,
        narrator: name.narrator,
        year: name.year,
        files: Vec::new(),
    })
}

/// What a book's folder or file name says beside its title.
#[derive(Debug, Default, PartialEq, Eq)]
struct Name {
    title: String,
    /// A leading `3 - `, `Book 3 - `, `Vol. 3.` .
    position: Option<String>,
    /// A `(1997)` or `- 1997 -`.
    year: Option<i32>,
    /// `{Narrator}`.
    narrator: Option<String>,
}

impl Name {
    fn parse(name: &str) -> Name {
        static POSITION: LazyLock<Option<Regex>> = LazyLock::new(|| {
            Regex::new(
                r"(?i)^(?:(?:book|vol(?:ume)?|part|#)\.?\s*)?(\d{1,3}(?:\.\d)?)\s*(?:[-–.:]\s+|\s+-\s+)(.+)$",
            )
            .ok()
        });
        static YEAR: LazyLock<Option<Regex>> =
            LazyLock::new(|| Regex::new(r"(?:^|[\s(\[-])((?:1[5-9]|20)\d\d)(?:[)\]]|\s+-|$)").ok());
        static NARRATOR: LazyLock<Option<Regex>> =
            LazyLock::new(|| Regex::new(r"\{([^}]+)\}").ok());
        let mut out = Name {
            narrator: NARRATOR
                .as_ref()
                .and_then(|re| re.captures(name))
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim().to_string()),
            ..Default::default()
        };
        let mut title = name.to_string();
        if let Some(caps) = YEAR.as_ref().and_then(|re| re.captures(&title)) {
            out.year = caps.get(1).and_then(|m| m.as_str().parse().ok());
        }
        title = strip_brackets(&title);
        if out.year.is_some() {
            // `1997 - Title` or `Title - 1997`.
            title = title
                .split(" - ")
                .filter(|part| part.trim().parse::<i32>().ok() != out.year)
                .collect::<Vec<_>>()
                .join(" - ");
        }
        if let Some(caps) = POSITION.as_ref().and_then(|re| re.captures(&title))
            && let (Some(position), Some(rest)) = (caps.get(1), caps.get(2))
        {
            out.position = Some(position.as_str().trim_start_matches('0').to_string())
                .filter(|p| !p.is_empty())
                .or_else(|| Some("0".to_string()));
            title = rest.as_str().to_string();
        }
        out.title = tidy(&title);
        if out.title.is_empty() {
            out.title = tidy(name);
        }
        out
    }
}

/// `Title (12)` as Calibre names a book's folder, without the id.
fn calibre_folder(name: &str) -> String {
    static RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\s*\(\d+\)$").ok());
    match RE.as_ref() {
        Some(re) => re.replace(name, "").to_string(),
        None => name.to_string(),
    }
}

/// `title` without the `Author - ` or ` - Author` its file name carries.
fn drop_author(title: &str, author: &str) -> String {
    let lower = title.to_lowercase();
    let author_lower = author.to_lowercase();
    if let Some(rest) = lower.strip_prefix(&format!("{author_lower} - ")) {
        return title[title.len() - rest.len()..].trim().to_string();
    }
    if lower.ends_with(&format!(" - {author_lower}")) {
        return title[..title.len() - author.len() - 3].trim().to_string();
    }
    title.to_string()
}

/// A folder or file name as a title: underscores as spaces, runs of
/// whitespace as one.
fn tidy(name: &str) -> String {
    name.replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Compare two names with their numbers as numbers: `Part 2` before
/// `Part 10`.
pub(crate) fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.chars().flat_map(char::to_lowercase) {
            let digit = c.is_ascii_digit();
            match out.last_mut() {
                Some((was_digit, chunk)) if *was_digit == digit => chunk.push(c),
                _ => out.push((digit, c.to_string())),
            }
        }
        out
    }
    let (a, b) = (chunks(a), chunks(b));
    for ((a_digit, a), (b_digit, b)) in a.iter().zip(&b) {
        let order = if *a_digit && *b_digit {
            let (a_trim, b_trim) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
            a_trim
                .len()
                .cmp(&b_trim.len())
                .then_with(|| a_trim.cmp(b_trim))
        } else {
            a.cmp(b)
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(root: &Path, files: &[&str]) -> Vec<BookGroup> {
        let files: Vec<PathBuf> = files.iter().map(|f| root.join(f)).collect();
        group_books(&files, &[root.to_path_buf()], LibraryId::new())
    }

    fn names(root: &Path, group: &BookGroup) -> Vec<String> {
        group
            .files
            .iter()
            .map(|f| f.strip_prefix(root).unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn folders_are_audiobooks_and_disc_folders_their_parts() {
        let root = Path::new("/lib");
        let found = groups(
            root,
            &[
                "Brandon Sanderson/Mistborn/02 - The Well of Ascension/Disc 10/01.mp3",
                "Brandon Sanderson/Mistborn/02 - The Well of Ascension/Disc 2/01.mp3",
                "Brandon Sanderson/Mistborn/02 - The Well of Ascension/Disc 2/10.mp3",
                "Brandon Sanderson/Mistborn/02 - The Well of Ascension/Disc 2/9.mp3",
                "Andy Weir/Project Hail Mary (2021) {Ray Porter}/Project Hail Mary.m4b",
                "Dune/CD1/track.mp3",
                "Loose Book.m4b",
            ],
        );
        assert_eq!(found.len(), 4);
        let well = &found[0];
        assert_eq!(well.kind, WorkKind::AudioBook);
        assert_eq!(well.title, "The Well of Ascension");
        assert_eq!(well.author.as_deref(), Some("Brandon Sanderson"));
        assert_eq!(well.series.as_deref(), Some("Mistborn"));
        assert_eq!(well.series_position.as_deref(), Some("2"));
        assert_eq!(
            names(&well.parent, well),
            [
                "Disc 2/01.mp3",
                "Disc 2/9.mp3",
                "Disc 2/10.mp3",
                "Disc 10/01.mp3"
            ]
        );
        let hail = &found[1];
        assert_eq!(hail.title, "Project Hail Mary");
        assert_eq!(hail.year, Some(2021));
        assert_eq!(hail.narrator.as_deref(), Some("Ray Porter"));
        assert_eq!(hail.series, None);
        assert_eq!(found[2].title, "Dune");
        assert_eq!(found[2].author, None);
        assert!(found[2].dir.as_deref().is_some_and(|d| d.ends_with("Dune")));
        assert_eq!(found[3].title, "Loose Book");
        assert_eq!(found[3].dir, None, "a library's root is no book's folder");
    }

    #[test]
    fn a_folder_of_differently_named_m4bs_is_several_books() {
        let root = Path::new("/lib");
        let found = groups(
            root,
            &[
                "Brandon Sanderson/Elantris.m4b",
                "Brandon Sanderson/Warbreaker.m4b",
                "Tolkien/The Hobbit/The Hobbit (Inglis).m4b",
                "Tolkien/The Hobbit/The Hobbit (Serkis).m4b",
                "Tolkien/Silmarillion/Part 1.m4b",
                "Tolkien/Silmarillion/Part 2.m4b",
            ],
        );
        let titles: Vec<_> = found.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Elantris", "Warbreaker", "The Hobbit", "Silmarillion"]
        );
        assert_eq!(found[0].author.as_deref(), Some("Brandon Sanderson"));
        assert_eq!(found[0].dir, None, "an author's folder is no one book's");
        assert_eq!(found[2].files.len(), 2, "two recordings of one book");
        assert_eq!(found[3].files.len(), 2, "one book's parts");
    }

    #[test]
    fn an_ebooks_formats_share_its_name_and_folder() {
        let root = Path::new("/lib");
        let found = groups(
            root,
            &[
                "Jane Austen/Pride and Prejudice (12)/Pride and Prejudice - Jane Austen.epub",
                "Jane Austen/Pride and Prejudice (12)/Pride and Prejudice - Jane Austen.pdf",
                "Jane Austen/Pride and Prejudice (12)/cover.jpg",
                "Jane Austen/Emma.epub",
                "Jane Austen/Jane Austen - Persuasion.mobi",
                "Frankenstein.epub",
            ],
        );
        assert_eq!(found.len(), 4);
        let pride = &found[0];
        assert_eq!(pride.kind, WorkKind::Book);
        assert_eq!(pride.title, "Pride and Prejudice");
        assert_eq!(pride.author.as_deref(), Some("Jane Austen"));
        assert_eq!(pride.files.len(), 2);
        assert!(pride.dir.is_some(), "Calibre's folder is the book's own");
        assert_eq!(found[1].title, "Emma");
        assert_eq!(found[1].dir, None);
        assert_eq!(found[2].title, "Persuasion");
        assert_eq!(found[3].title, "Frankenstein");
        assert_eq!(found[3].author, None);
    }

    #[test]
    fn numbers_sort_as_numbers() {
        let mut names = vec!["Part 10", "part 2", "Part 1", "Intro"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["Intro", "Part 1", "part 2", "Part 10"]);
        assert_eq!(natural_cmp("01", "1"), Ordering::Equal);
    }

    #[test]
    fn disc_folders_are_recognised() {
        assert_eq!(disc_folder("Disc 1"), Some(1));
        assert_eq!(disc_folder("CD02"), Some(2));
        assert_eq!(disc_folder("disk_3"), Some(3));
        assert_eq!(disc_folder("Discworld"), None);
    }
}
