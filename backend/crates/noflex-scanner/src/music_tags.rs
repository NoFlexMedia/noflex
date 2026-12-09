// SPDX-License-Identifier: AGPL-3.0-only
//
// What a music file's tags say, read from ffprobe's lower-cased tag map.
// Formats spell the same field differently (ID3 `album_artist`, Vorbis
// `ALBUMARTIST`, APE `Album Artist`, MP4 `----:com.apple.iTunes:MusicBrainz
// Album Id` as `musicbrainz album id`), so keys are compared with everything
// but letters and digits removed.

use std::collections::BTreeMap;

use noflex_storage::music::{AlbumType, ReplayGainTags};

/// The album artist of a compilation, under whom every compilation is
/// filed, as MusicBrainz names it.
pub const VARIOUS_ARTISTS: &str = "Various Artists";

/// One credited performer, as tagged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Performer {
    pub name: String,
    pub featured: bool,
    /// A MusicBrainz artist id, where the tags pair one with this name.
    pub mbid: Option<String>,
}

/// What a music file's tags say. Every field is optional: an untagged file
/// falls back to its path.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MusicTags {
    pub title: Option<String>,
    /// The performers as one credit, like "Daft Punk feat. Pharrell Williams".
    pub artist_credit: Option<String>,
    pub performers: Vec<Performer>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub album_artist_mbid: Option<String>,
    pub album_artist_sort: Option<String>,
    pub artist_sort: Option<String>,
    pub track: Option<u32>,
    pub track_total: Option<u32>,
    pub disc: Option<u32>,
    pub disc_total: Option<u32>,
    pub year: Option<i32>,
    /// `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    pub date: Option<String>,
    pub original_year: Option<i32>,
    pub genres: Vec<String>,
    pub moods: Vec<String>,
    pub compilation: bool,
    pub album_type: Option<AlbumType>,
    pub mb_recording: Option<String>,
    pub mb_release: Option<String>,
    pub mb_release_group: Option<String>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    pub composer: Option<String>,
    pub isrc: Option<String>,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    pub replay_gain: ReplayGainTags,
    pub embedded_lyrics: bool,
}

/// `key` with everything but ASCII letters and digits removed, lower-cased.
fn fold(key: &str) -> String {
    key.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

struct Folded(BTreeMap<String, String>);

impl Folded {
    fn new(tags: &BTreeMap<String, String>) -> Self {
        let mut folded = BTreeMap::new();
        for (key, value) in tags {
            let value = value.trim();
            if !value.is_empty() {
                // The first spelling wins; ffprobe's keys are already unique.
                folded.entry(fold(key)).or_insert_with(|| value.to_string());
            }
        }
        Self(folded)
    }

    fn get(&self, keys: &[&str]) -> Option<&str> {
        keys.iter()
            .find_map(|k| self.0.get(&fold(k)).map(String::as_str))
    }

    fn text(&self, keys: &[&str]) -> Option<String> {
        self.get(keys).map(str::to_string)
    }

    /// `n` and `n/total`, the forms ID3 and MP4 write.
    fn numbered(&self, keys: &[&str]) -> (Option<u32>, Option<u32>) {
        let Some(value) = self.get(keys) else {
            return (None, None);
        };
        let mut parts = value.splitn(2, '/');
        let number = parts.next().and_then(|n| n.trim().parse().ok());
        let total = parts.next().and_then(|n| n.trim().parse().ok());
        (number.filter(|n| *n > 0), total.filter(|n| *n > 0))
    }

    fn number(&self, keys: &[&str]) -> Option<u32> {
        self.get(keys)?
            .split('/')
            .next()?
            .trim()
            .parse()
            .ok()
            .filter(|n| *n > 0)
    }

    fn any_key_starting(&self, prefix: &str) -> bool {
        self.0.keys().any(|k| k.starts_with(prefix))
    }
}

/// Splits a multi-valued tag: ffmpeg joins a repeated Vorbis comment with
/// `;`, and taggers write `;` or a NUL-turned-`/` between ID3 values.
fn split_values(value: &str, slash: bool) -> Vec<String> {
    value
        .split(|c| c == ';' || c == '\0' || (slash && c == '/'))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect()
}

/// The year a date tag starts with: `2019`, `2019-03-01`, `2019-03-01T…`.
fn year_of(date: &str) -> Option<i32> {
    let digits: String = date.trim().chars().take(4).collect();
    (digits.len() == 4 && digits.chars().all(|c| c.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
        .filter(|y| (1000..=9999).contains(y))
}

/// `YYYY`, `YYYY-MM` or `YYYY-MM-DD` from the front of a date tag.
fn normalized_date(date: &str) -> Option<String> {
    let date = date.trim();
    for len in [10, 7, 4] {
        let Some(head) = date.get(..len) else {
            continue;
        };
        let shaped = head.char_indices().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        });
        if shaped {
            return Some(head.to_string());
        }
    }
    None
}

/// `-6.53 dB` → -6.53.
fn decibels(value: &str) -> Option<f64> {
    let number = value
        .trim()
        .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c.is_whitespace());
    number.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Markers after which a credit names featured performers.
const FEATURING: &[&str] = &[" feat. ", " feat ", " ft. ", " featuring ", " with "];

/// The performers a single artist credit names: what precedes a featuring
/// marker is the main credit, what follows it featured. `&` and `,` stay
/// inside names, since "Simon & Garfunkel" is one act.
fn parse_credit(credit: &str) -> Vec<(String, bool)> {
    let lower = credit.to_lowercase();
    let split = FEATURING
        .iter()
        .filter_map(|marker| lower.find(marker).map(|at| (at, marker.len())))
        .min_by_key(|(at, _)| *at);
    let (main, featured) = match split {
        Some((at, len)) => (&credit[..at], Some(&credit[at + len..])),
        None => (credit, None),
    };
    let mut out: Vec<(String, bool)> = split_values(main, false)
        .into_iter()
        .map(|name| (name, false))
        .collect();
    if let Some(featured) = featured {
        let featured = featured.trim().trim_end_matches(')').trim();
        for name in featured.split([',', '&', ';']) {
            let name = name.trim();
            if !name.is_empty() {
                out.push((name.to_string(), true));
            }
        }
    }
    out
}

impl MusicTags {
    /// What `tags` say. Absent and malformed values are left out.
    #[must_use]
    pub fn read(tags: &BTreeMap<String, String>) -> Self {
        let t = Folded::new(tags);
        let artist_credit = t.text(&["artist"]);
        let (track, track_total_inline) = t.numbered(&["track", "tracknumber", "trck"]);
        let (disc, disc_total_inline) = t.numbered(&["disc", "discnumber", "tpos"]);
        let date = t.get(&["date", "year", "originaldate"]);
        let original = t.get(&["originaldate", "originalyear", "tdor", "tory"]);
        let compilation = t
            .get(&["compilation", "tcmp", "cpil"])
            .is_some_and(|v| matches!(v, "1" | "true" | "yes"))
            || t.get(&["musicbrainzalbumartistid", "musicbrainzalbumartist"])
                == Some("89ad4ac3-39f7-470e-963a-56509c546377");
        let release_type = t.get(&["releasetype", "musicbrainzalbumtype"]);

        let performers = Self::performers(&t, artist_credit.as_deref());
        Self {
            title: t.text(&["title"]),
            artist_credit,
            performers,
            album: t.text(&["album"]),
            album_artist: t.text(&["albumartist", "album artist", "band"]),
            album_artist_mbid: t
                .get(&["musicbrainzalbumartistid"])
                .and_then(|ids| split_values(ids, true).into_iter().next()),
            album_artist_sort: t.text(&["albumartistsort", "sortalbumartist", "tso2"]),
            artist_sort: t.text(&["artistsort", "sortartist", "tsop"]),
            track,
            track_total: track_total_inline.or_else(|| t.number(&["tracktotal", "totaltracks"])),
            disc,
            disc_total: disc_total_inline.or_else(|| t.number(&["disctotal", "totaldiscs"])),
            year: date.and_then(year_of),
            date: date.and_then(normalized_date),
            original_year: original.and_then(year_of),
            genres: t
                .get(&["genre"])
                .map(|g| split_values(g, true))
                .unwrap_or_default(),
            moods: t
                .get(&["mood"])
                .map(|g| split_values(g, true))
                .unwrap_or_default(),
            compilation,
            album_type: release_type.map(AlbumType::from_release_type),
            mb_recording: t.text(&["musicbrainztrackid", "musicbrainzrecordingid"]),
            mb_release: t.text(&["musicbrainzalbumid", "musicbrainzreleaseid"]),
            mb_release_group: t.text(&["musicbrainzreleasegroupid"]),
            label: t.text(&["label", "organization", "publisher"]),
            catalog_number: t.text(&["catalognumber", "catalog"]),
            composer: t.text(&["composer"]),
            isrc: t.text(&["isrc", "tsrc"]),
            bpm: t
                .get(&["bpm", "tbpm", "tmpo"])
                .and_then(|b| b.trim().parse::<f64>().ok())
                .filter(|b| *b > 0.0 && b.is_finite()),
            musical_key: t.text(&["initialkey", "key", "tkey"]),
            replay_gain: ReplayGainTags {
                track_gain_db: t.get(&["replaygaintrackgain"]).and_then(decibels),
                track_peak: t.get(&["replaygaintrackpeak"]).and_then(decibels),
                album_gain_db: t.get(&["replaygainalbumgain"]).and_then(decibels),
                album_peak: t.get(&["replaygainalbumpeak"]).and_then(decibels),
            },
            embedded_lyrics: t.any_key_starting("lyrics") || t.any_key_starting("unsyncedlyrics"),
        }
    }

    /// Performers from a multi-valued `artists` tag where there is one (it
    /// lists each act whole), else from the credit, paired with MusicBrainz
    /// ids positionally when the counts agree.
    fn performers(t: &Folded, credit: Option<&str>) -> Vec<Performer> {
        let from_credit = credit.map(parse_credit).unwrap_or_default();
        let names: Vec<(String, bool)> = match t.get(&["artists"]) {
            Some(list) => split_values(list, false)
                .into_iter()
                .map(|name| {
                    let featured = from_credit
                        .iter()
                        .any(|(n, f)| *f && n.eq_ignore_ascii_case(&name));
                    (name, featured)
                })
                .collect(),
            None => from_credit,
        };
        let ids = t
            .get(&["musicbrainzartistid"])
            .map(|ids| split_values(ids, true))
            .unwrap_or_default();
        let paired = ids.len() == names.len();
        names
            .into_iter()
            .enumerate()
            .map(|(i, (name, featured))| Performer {
                name,
                featured,
                mbid: paired.then(|| ids[i].clone()),
            })
            .collect()
    }

    /// Who the album is filed under: "Various Artists" for a compilation,
    /// else the album artist, else the first main performer.
    #[must_use]
    pub fn filing_artist(&self) -> Option<String> {
        if self.compilation
            || self
                .album_artist
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(VARIOUS_ARTISTS))
        {
            return Some(VARIOUS_ARTISTS.to_string());
        }
        self.album_artist.clone().or_else(|| {
            self.performers
                .iter()
                .find(|p| !p.featured)
                .map(|p| p.name.clone())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_lowercase(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn reads_vorbis_spellings() {
        let t = MusicTags::read(&tags(&[
            ("TITLE", "So What"),
            ("ARTIST", "Miles Davis"),
            ("ALBUM", "Kind of Blue"),
            ("ALBUMARTIST", "Miles Davis"),
            ("TRACKNUMBER", "1"),
            ("TRACKTOTAL", "5"),
            ("DISCNUMBER", "1"),
            ("DISCTOTAL", "1"),
            ("DATE", "1997-10-07"),
            ("ORIGINALDATE", "1959-08-17"),
            ("GENRE", "Jazz;Modal Jazz"),
            ("RELEASETYPE", "album"),
            ("MUSICBRAINZ_ALBUMID", "rel"),
            ("MUSICBRAINZ_RELEASEGROUPID", "rg"),
            ("MUSICBRAINZ_TRACKID", "rec"),
            ("MUSICBRAINZ_ARTISTID", "art"),
            ("REPLAYGAIN_TRACK_GAIN", "-6.53 dB"),
            ("REPLAYGAIN_TRACK_PEAK", "0.988"),
        ]));
        assert_eq!(t.title.as_deref(), Some("So What"));
        assert_eq!((t.track, t.track_total), (Some(1), Some(5)));
        assert_eq!((t.disc, t.disc_total), (Some(1), Some(1)));
        assert_eq!((t.year, t.original_year), (Some(1997), Some(1959)));
        assert_eq!(t.date.as_deref(), Some("1997-10-07"));
        assert_eq!(t.genres, ["Jazz", "Modal Jazz"]);
        assert_eq!(t.album_type, Some(AlbumType::Album));
        assert_eq!(t.mb_release.as_deref(), Some("rel"));
        assert_eq!(t.mb_release_group.as_deref(), Some("rg"));
        assert_eq!(t.mb_recording.as_deref(), Some("rec"));
        assert_eq!(t.performers[0].mbid.as_deref(), Some("art"));
        assert_eq!(t.replay_gain.track_gain_db, Some(-6.53));
        assert_eq!(t.replay_gain.track_peak, Some(0.988));
        assert_eq!(t.filing_artist().as_deref(), Some("Miles Davis"));
    }

    #[test]
    fn reads_id3_and_mp4_spellings() {
        let t = MusicTags::read(&tags(&[
            ("album_artist", "Daft Punk"),
            ("track", "3/13"),
            ("disc", "2/2"),
            ("MusicBrainz Album Id", "rel"),
            ("compilation", "0"),
            ("TBPM", "116"),
        ]));
        assert_eq!(t.album_artist.as_deref(), Some("Daft Punk"));
        assert_eq!((t.track, t.track_total), (Some(3), Some(13)));
        assert_eq!((t.disc, t.disc_total), (Some(2), Some(2)));
        assert_eq!(t.mb_release.as_deref(), Some("rel"));
        assert!(!t.compilation);
        assert_eq!(t.bpm, Some(116.0));
    }

    #[test]
    fn featured_performers_split_but_duos_stay_whole() {
        let t = MusicTags::read(&tags(&[(
            "artist",
            "Daft Punk feat. Pharrell Williams & Nile Rodgers",
        )]));
        let names: Vec<_> = t
            .performers
            .iter()
            .map(|p| (p.name.as_str(), p.featured))
            .collect();
        assert_eq!(
            names,
            [
                ("Daft Punk", false),
                ("Pharrell Williams", true),
                ("Nile Rodgers", true)
            ]
        );
        let duo = MusicTags::read(&tags(&[("artist", "Simon & Garfunkel")]));
        assert_eq!(duo.performers.len(), 1);
        assert_eq!(duo.filing_artist().as_deref(), Some("Simon & Garfunkel"));
    }

    #[test]
    fn an_artists_list_outranks_the_credit() {
        let t = MusicTags::read(&tags(&[
            ("artist", "Jay-Z & Kanye West feat. Frank Ocean"),
            ("artists", "Jay-Z;Kanye West;Frank Ocean"),
            ("musicbrainz_artistid", "a;b;c"),
        ]));
        let got: Vec<_> = t
            .performers
            .iter()
            .map(|p| (p.name.as_str(), p.featured, p.mbid.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("Jay-Z", false, Some("a")),
                ("Kanye West", false, Some("b")),
                ("Frank Ocean", true, Some("c"))
            ]
        );
    }

    #[test]
    fn compilations_file_under_various_artists() {
        let flagged = MusicTags::read(&tags(&[("artist", "Someone"), ("TCMP", "1")]));
        assert_eq!(flagged.filing_artist().as_deref(), Some(VARIOUS_ARTISTS));
        let named = MusicTags::read(&tags(&[("albumartist", "various artists")]));
        assert_eq!(named.filing_artist().as_deref(), Some(VARIOUS_ARTISTS));
    }

    #[test]
    fn lyrics_in_any_language_count() {
        assert!(MusicTags::read(&tags(&[("lyrics-eng", "words")])).embedded_lyrics);
        assert!(MusicTags::read(&tags(&[("UNSYNCEDLYRICS", "words")])).embedded_lyrics);
        assert!(!MusicTags::read(&tags(&[("title", "x")])).embedded_lyrics);
    }
}
