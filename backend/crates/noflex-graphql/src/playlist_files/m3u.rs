// SPDX-License-Identifier: AGPL-3.0-only
//
// M3U and M3U8 playlist files: reading one another player wrote, matching
// its entries to the library's tracks, and writing one of ours. Pure: the
// resolvers in `super` read storage and hand the rows in.

use std::collections::HashMap;

use noflex_core::{LibraryId, WorkId};
use noflex_storage::playlists::TrackFile;

/// How far an `#EXTINF` length may be from a track's and still name it.
const LENGTH_SLACK_S: f64 = 3.0;

/// A playlist file's entries in order, and the title it gives itself.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct M3u {
    /// From `#PLAYLIST:`.
    pub title: Option<String>,
    pub entries: Vec<Entry>,
}

/// One entry: the line naming it, and what an `#EXTINF` before it said.
#[derive(Debug, PartialEq)]
pub(crate) struct Entry {
    /// As written, trimmed.
    pub line: String,
    pub info: Option<ExtInf>,
}

/// What an `#EXTINF:<seconds>,<artist> - <title>` line says.
#[derive(Debug, PartialEq)]
pub(crate) struct ExtInf {
    /// `None` for a length of -1 (unknown) or none.
    pub seconds: Option<f64>,
    pub artist: Option<String>,
    pub title: String,
}

impl M3u {
    /// Read a playlist file: UTF-8 (with or without a byte-order mark), or
    /// Latin-1 where it isn't valid UTF-8, as `.m3u` files from Windows
    /// players often aren't. Lines may end in `\n`, `\r\n` or `\r`; comments
    /// other than `#EXTINF` and `#PLAYLIST` are skipped.
    pub(crate) fn parse(bytes: &[u8]) -> Self {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let text = match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
        };
        let mut out = Self::default();
        let mut info = None;
        for line in text.split(['\n', '\r']) {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(rest) = strip_prefix_ignore_case(line, "#EXTINF:") {
                info = ExtInf::parse(rest);
            } else if let Some(rest) = strip_prefix_ignore_case(line, "#PLAYLIST:") {
                let title = rest.trim();
                if !title.is_empty() {
                    out.title = Some(title.to_string());
                }
            } else if !line.starts_with('#') {
                out.entries.push(Entry {
                    line: line.to_string(),
                    info: info.take(),
                });
            }
        }
        out
    }
}

fn strip_prefix_ignore_case<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let head = line.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &line[prefix.len()..])
}

impl ExtInf {
    fn parse(rest: &str) -> Option<Self> {
        // `<length>[ key="value"…],<display>`: attributes can hold commas
        // only inside quotes, so the display starts at the first comma
        // outside them.
        let mut quoted = false;
        let comma = rest.char_indices().find_map(|(i, c)| match c {
            '"' => {
                quoted = !quoted;
                None
            }
            ',' if !quoted => Some(i),
            _ => None,
        })?;
        let seconds = rest[..comma]
            .split_whitespace()
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|s| *s > 0.0);
        let display = rest[comma + 1..].trim();
        if display.is_empty() {
            return None;
        }
        let (artist, title) = match display.split_once(" - ") {
            Some((artist, title)) if !artist.trim().is_empty() && !title.trim().is_empty() => {
                (Some(artist.trim().to_string()), title.trim().to_string())
            }
            _ => (None, display.to_string()),
        };
        Some(Self {
            seconds,
            artist,
            title,
        })
    }
}

/// The components of a path an entry names, or `None` for a URL other than
/// `file://`. Separators may be either slash; `.` and `..` drop out (a
/// relative entry is matched by its tail), as does a Windows drive.
fn components(path: &str) -> Vec<String> {
    path.split(['/', '\\'])
        .filter(|c| !c.is_empty() && *c != "." && *c != "..")
        .enumerate()
        .filter(|(i, c)| !(*i == 0 && is_drive(c)))
        .map(|(_, c)| c.to_string())
        .collect()
}

fn is_drive(component: &str) -> bool {
    let b = component.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// The paths an entry's line could mean, most literal first: as written,
/// then percent-decoded where it has escapes. A `file://` URL is always
/// decoded; any other URL names no path.
fn entry_paths(line: &str) -> Vec<Vec<String>> {
    if let Some(rest) = strip_prefix_ignore_case(line, "file://") {
        let rest = strip_prefix_ignore_case(rest, "localhost").unwrap_or(rest);
        return vec![components(&percent_decode(rest))];
    }
    if let Some((scheme, _)) = line.split_once("://")
        && !scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    {
        return Vec::new();
    }
    let mut paths = vec![components(line)];
    if line.contains('%') {
        let decoded = percent_decode(line);
        if decoded != line {
            paths.push(components(&decoded));
        }
    }
    paths
}

/// `%XX` escapes decoded as UTF-8 (Latin-1 where the result isn't).
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out.clone()).unwrap_or_else(|_| out.into_iter().map(char::from).collect())
}

/// Lowercase letters and digits only, so punctuation, spacing and case
/// don't keep a title from matching.
fn fold(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// A path tail naming one track, or several.
#[derive(Debug, Clone, Copy)]
enum Slot {
    One(WorkId),
    Many,
}

impl Slot {
    fn add(slot: Option<Self>, track: WorkId) -> Self {
        match slot {
            None => Self::One(track),
            Some(Self::One(t)) if t == track => Self::One(t),
            Some(_) => Self::Many,
        }
    }
}

/// The library's tracks, indexed by every way an entry may name them.
pub(crate) struct Matcher<'a> {
    /// Each file's path relative to its library's root, by every tail of
    /// it: `Album/01.flac` and `01.flac` as well as `Artist/Album/01.flac`.
    tails: HashMap<String, Slot>,
    /// The same, case-folded.
    folded_tails: HashMap<String, Slot>,
    /// By folded title.
    titles: HashMap<String, Vec<&'a TrackFile>>,
}

/// The path of `file` under the root of `roots` it's in, in components;
/// the file name alone where it's under none of them.
fn relative_components(
    file: &TrackFile,
    roots: &HashMap<LibraryId, Vec<Vec<String>>>,
) -> Vec<String> {
    let path = components(&file.path);
    let under = roots
        .get(&file.library)
        .into_iter()
        .flatten()
        .filter(|root| path.len() > root.len() && path.starts_with(root))
        .map(Vec::len)
        .max();
    match under {
        Some(depth) => path[depth..].to_vec(),
        None => path.last().cloned().into_iter().collect(),
    }
}

impl<'a> Matcher<'a> {
    /// Index `files`, each under the root of `roots` (each library's paths)
    /// it's in.
    pub(crate) fn new(files: &'a [TrackFile], roots: &[(LibraryId, Vec<String>)]) -> Self {
        let roots = root_components(roots);
        let mut tails = HashMap::new();
        let mut folded_tails = HashMap::new();
        let mut titles: HashMap<String, Vec<&TrackFile>> = HashMap::new();
        for file in files {
            let relative = relative_components(file, &roots);
            for start in 0..relative.len() {
                let tail = relative[start..].join("/");
                let folded = tail.to_lowercase();
                tails.insert(
                    tail.clone(),
                    Slot::add(tails.get(&tail).copied(), file.track),
                );
                folded_tails.insert(
                    folded.clone(),
                    Slot::add(folded_tails.get(&folded).copied(), file.track),
                );
            }
            titles.entry(fold(&file.title)).or_default().push(file);
        }
        Self {
            tails,
            folded_tails,
            titles,
        }
    }

    /// The track `entry` names: by its path (relative to any library root,
    /// as written, then ignoring case), then by its `#EXTINF` artist, title
    /// and length. `None` where nothing, or more than one track, fits.
    pub(crate) fn find(&self, entry: &Entry) -> Option<WorkId> {
        let paths = entry_paths(&entry.line);
        paths
            .iter()
            .find_map(|path| Self::by_tail(&self.tails, path, false))
            .or_else(|| {
                paths
                    .iter()
                    .find_map(|path| Self::by_tail(&self.folded_tails, path, true))
            })
            .or_else(|| entry.info.as_ref().and_then(|info| self.by_info(info)))
    }

    /// The track the longest tail of `path` the index knows names. A tail
    /// naming several stops the search, as a shorter one names as many; so
    /// does reaching the file name alone in a longer path, which says too
    /// little to trust when the folders above it didn't match.
    fn by_tail(index: &HashMap<String, Slot>, path: &[String], fold: bool) -> Option<WorkId> {
        let shortest = path.len().min(2);
        for start in 0..=path.len().saturating_sub(shortest) {
            let mut tail = path[start..].join("/");
            if fold {
                tail = tail.to_lowercase();
            }
            match index.get(&tail) {
                Some(Slot::One(track)) => return Some(*track),
                Some(Slot::Many) => return None,
                None => {}
            }
        }
        None
    }

    fn by_info(&self, info: &ExtInf) -> Option<WorkId> {
        let artist = info.artist.as_deref().map(fold);
        // A title with " - " in it reads as artist and title; try it whole too.
        let whole = info
            .artist
            .as_ref()
            .map(|artist| format!("{artist} - {}", info.title));
        let tries = [
            (fold(&info.title), artist.as_deref()),
            (whole.as_deref().map(fold).unwrap_or_default(), None),
        ];
        tries.iter().find_map(|(title, artist)| {
            if title.is_empty() {
                return None;
            }
            self.pick(self.titles.get(title)?, *artist, info.seconds)
        })
    }

    /// The one track among `candidates` by `artist` (where given) whose
    /// length is near `seconds` (where known); the nearest in length where
    /// several fit and one is strictly nearest.
    fn pick(
        &self,
        candidates: &[&TrackFile],
        artist: Option<&str>,
        seconds: Option<f64>,
    ) -> Option<WorkId> {
        let fits: Vec<(&TrackFile, Option<f64>)> = candidates
            .iter()
            .filter(|file| match artist {
                Some(artist) if !artist.is_empty() => {
                    let credit = fold(file.artist_credit.as_deref().unwrap_or_default());
                    !credit.is_empty() && (credit.contains(artist) || artist.contains(&credit))
                }
                _ => true,
            })
            .map(|file| {
                let off = seconds
                    .zip(file.runtime_ms)
                    .map(|(s, ms)| (s - ms as f64 / 1000.0).abs());
                (*file, off)
            })
            .filter(|(_, off)| off.is_none_or(|off| off <= LENGTH_SLACK_S))
            .collect();
        let mut tracks: Vec<WorkId> = Vec::new();
        for (file, _) in &fits {
            if !tracks.contains(&file.track) {
                tracks.push(file.track);
            }
        }
        match tracks.as_slice() {
            [] => None,
            [one] => Some(*one),
            _ => {
                let mut by_off: Vec<(f64, WorkId)> = fits
                    .iter()
                    .filter_map(|(f, off)| off.map(|off| (off, f.track)))
                    .collect();
                by_off.sort_by(|a, b| a.0.total_cmp(&b.0));
                match by_off.as_slice() {
                    [(best, track), (next, other), ..] if best < next || track == other => {
                        Some(*track)
                    }
                    [(_, track)] => Some(*track),
                    _ => None,
                }
            }
        }
    }
}

fn root_components(roots: &[(LibraryId, Vec<String>)]) -> HashMap<LibraryId, Vec<Vec<String>>> {
    roots
        .iter()
        .map(|(library, paths)| (*library, paths.iter().map(|p| components(p)).collect()))
        .collect()
}

/// Write `files` (one per entry, in order) as an M3U8 playlist titled
/// `title`: `#EXTINF` with the length, artist and title, then the file's
/// path relative to its library's root, with forward slashes. Saved at a
/// library's root, it plays in any player that reads the same disks, and
/// imports back here from anywhere.
pub(crate) fn write(
    title: &str,
    files: &[&TrackFile],
    roots: &[(LibraryId, Vec<String>)],
) -> String {
    let roots = root_components(roots);
    let one_line = |text: &str| text.replace(['\r', '\n'], " ");
    let mut out = format!("#EXTM3U\n#PLAYLIST:{}\n", one_line(title));
    for file in files {
        let seconds = file
            .runtime_ms
            .map_or(-1, |ms| (ms as f64 / 1000.0).round() as i64);
        let name = match file.artist_credit.as_deref().filter(|a| !a.is_empty()) {
            Some(artist) => format!("{} - {}", one_line(artist), one_line(&file.title)),
            None => one_line(&file.title),
        };
        out.push_str(&format!(
            "#EXTINF:{seconds},{name}\n{}\n",
            relative_components(file, &roots).join("/")
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(library: LibraryId, path: &str, title: &str, artist: &str, ms: i64) -> TrackFile {
        TrackFile {
            track: WorkId::new(),
            library,
            path: path.into(),
            part: 0,
            title: title.into(),
            artist_credit: Some(artist.into()),
            runtime_ms: Some(ms),
        }
    }

    struct Fixture {
        roots: Vec<(LibraryId, Vec<String>)>,
        files: Vec<TrackFile>,
    }

    fn fixture() -> Fixture {
        let library = LibraryId::new();
        let files = vec![
            file(
                library,
                "/srv/music/Björk/Homogenic/01 Hunter.flac",
                "Hunter",
                "Björk",
                255_000,
            ),
            file(
                library,
                "/srv/music/Björk/Homogenic/02 Jóga.flac",
                "Jóga",
                "Björk",
                305_000,
            ),
            file(
                library,
                "/srv/music/Air/Moon Safari/01 Intro.flac",
                "La femme d'argent",
                "Air",
                427_000,
            ),
            file(
                library,
                "/srv/music/Other/Live/01 Intro.flac",
                "Intro",
                "Other",
                60_000,
            ),
            file(
                library,
                "/srv/music/Other/Live/02 Hunter.flac",
                "Hunter",
                "Other",
                200_000,
            ),
        ];
        Fixture {
            roots: vec![(library, vec!["/srv/music".into()])],
            files,
        }
    }

    fn found(fixture: &Fixture, text: &[u8]) -> Vec<Option<usize>> {
        let matcher = Matcher::new(&fixture.files, &fixture.roots);
        M3u::parse(text)
            .entries
            .iter()
            .map(|entry| {
                let track = matcher.find(entry)?;
                fixture.files.iter().position(|f| f.track == track)
            })
            .collect()
    }

    #[test]
    fn paths_match_however_another_player_wrote_them() {
        let f = fixture();
        let text = "#EXTM3U\r\n\
            /srv/music/Björk/Homogenic/01 Hunter.flac\r\n\
            ../Björk/Homogenic/02 Jóga.flac\r\n\
            D:\\Music\\Air\\Moon Safari\\01 Intro.flac\r\n\
            file:///mnt/nas/Other/Live/01%20Intro.flac\r\n\
            Other/Live/02%20Hunter.flac\r\n\
            BJÖRK/homogenic/01 HUNTER.FLAC\r\n";
        assert_eq!(
            found(&f, text.as_bytes()),
            [Some(0), Some(1), Some(2), Some(3), Some(4), Some(0)]
        );
    }

    #[test]
    fn a_file_name_alone_says_too_little_in_a_longer_path() {
        let f = fixture();
        // Two albums have an "01 Intro.flac", and neither is in Elsewhere.
        assert_eq!(
            found(&f, b"Elsewhere/Album/01 Intro.flac\n01 Intro.flac\n"),
            [None, None]
        );
        // One file in the library is named "02 Jóga.flac", but the folder
        // the entry names isn't the one it's in.
        assert_eq!(found(&f, "Elsewhere/Album/02 Jóga.flac".as_bytes()), [None]);
        assert_eq!(found(&f, "02 Jóga.flac".as_bytes()), [Some(1)]);
    }

    #[test]
    fn latin_1_files_read_as_latin_1() {
        let f = fixture();
        let mut text = b"#EXTM3U\n/srv/music/Bj".to_vec();
        text.push(0xF6); // ö in Latin-1
        text.extend_from_slice(b"rk/Homogenic/01 Hunter.flac\n");
        assert_eq!(found(&f, &text), [Some(0)]);
        // A byte-order mark is no part of the first line.
        assert_eq!(
            found(
                &f,
                "\u{feff}/srv/music/Björk/Homogenic/02 Jóga.flac".as_bytes()
            ),
            [Some(1)]
        );
    }

    #[test]
    fn extinf_names_a_track_the_path_doesnt() {
        let f = fixture();
        let text = "#EXTM3U\n\
            #EXTINF:254,Björk - Hunter\n\
            C:\\Users\\someone\\Music\\hunter.mp3\n\
            #EXTINF:201,Other - Hunter\n\
            http://example.com/stream/hunter\n\
            #EXTINF:-1,bjork - joga\n\
            missing.mp3\n\
            #EXTINF:428 tvg-id=\"a,b\",Air - La Femme d’Argent\n\
            nowhere.flac\n\
            #EXTINF:120,Somebody - Hunter\n\
            nope.flac\n\
            #EXTINF:198,Hunter\n\
            nope.flac\n";
        // "bjork" doesn't fold to "björk", so the third has no artist match.
        assert_eq!(
            found(&f, text.as_bytes()),
            [Some(0), Some(4), None, Some(2), None, Some(4)]
        );
    }

    #[test]
    fn a_playlist_names_itself_and_skips_other_comments() {
        let parsed = M3u::parse(
            b"#EXTM3U\n#PLAYLIST: Road trip \n#EXTGRP:x\n\na.flac\n#EXTINF:12,T\nb.flac\n",
        );
        assert_eq!(parsed.title.as_deref(), Some("Road trip"));
        assert_eq!(parsed.entries.len(), 2);
        assert_eq!(parsed.entries[0].info, None);
        assert_eq!(
            parsed.entries[1].info,
            Some(ExtInf {
                seconds: Some(12.0),
                artist: None,
                title: "T".into()
            })
        );
    }

    #[test]
    fn what_is_written_imports_back() {
        let f = fixture();
        let picked = [&f.files[2], &f.files[0]];
        let text = write("Mix\nTwo", &picked, &f.roots);
        assert_eq!(
            text,
            "#EXTM3U\n#PLAYLIST:Mix Two\n\
             #EXTINF:427,Air - La femme d'argent\nAir/Moon Safari/01 Intro.flac\n\
             #EXTINF:255,Björk - Hunter\nBjörk/Homogenic/01 Hunter.flac\n"
        );
        assert_eq!(found(&f, text.as_bytes()), [Some(2), Some(0)]);
    }
}
