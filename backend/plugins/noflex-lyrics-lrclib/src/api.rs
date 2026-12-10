// SPDX-License-Identifier: AGPL-3.0-only
//
// LRCLIB's API: request URLs and response parsing, pure so they're testable
// off-target against hand-written fixtures shaped like its answers (the real
// ones carry copyrighted words, so none are kept here).
//
// `/api/get` answers the one recording matching a track's artist, title,
// album and length (within two seconds); `/api/search` lists recordings by
// artist and title, from which the closest in length is taken when the
// exact lookup knows none (a different album, a remaster's few seconds).

use serde::Deserialize;

pub const API: &str = "https://lrclib.net/api";
/// Who's asking, as LRCLIB asks clients to say: the app and its homepage.
/// Nothing about the server or its people.
pub const USER_AGENT: &str = "NoFlex (https://github.com/NoFlexMedia/noflex)";
/// How far a search hit's length may be from the track's, in seconds.
const LENGTH_SLACK_SECS: f64 = 3.0;

pub fn headers() -> Vec<(String, String)> {
    vec![
        ("accept".into(), "application/json".into()),
        ("user-agent".into(), USER_AGENT.into()),
    ]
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

/// What a track is looked up by.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
}

impl Track {
    /// The track as LRCLIB knows it: the lead artist without those
    /// featured ("A feat. B" is "A"), the title without a featured credit
    /// ("Song (feat. B)" is "Song").
    pub fn new(artist: &str, title: &str, album: Option<&str>, duration_ms: Option<i64>) -> Self {
        Self {
            artist: without_featured(artist),
            title: without_featured(title),
            album: album
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .map(str::to_string),
            duration_ms: duration_ms.filter(|ms| *ms > 0),
        }
    }

    /// Whether there's enough to ask by.
    pub fn askable(&self) -> bool {
        !self.artist.is_empty() && !self.title.is_empty()
    }

    fn seconds(&self) -> Option<f64> {
        self.duration_ms.map(|ms| ms as f64 / 1000.0)
    }
}

/// `text` up to a featured credit, trimmed.
fn without_featured(text: &str) -> String {
    let lower = text.to_lowercase();
    let cut = [
        " feat. ",
        " feat ",
        " ft. ",
        " featuring ",
        " (feat",
        " [feat",
        " (ft.",
        " [ft.",
    ]
    .iter()
    .filter_map(|marker| lower.find(marker))
    .min();
    match cut {
        // Lower-casing can move byte offsets in a few scripts; keep the whole
        // text rather than cut it mid-character.
        Some(at) if text.is_char_boundary(at) => text[..at].trim().to_string(),
        _ => text.trim().to_string(),
    }
}

/// The one recording matching `track` exactly, length included.
pub fn get_url(track: &Track) -> String {
    let mut url = format!(
        "{API}/get?artist_name={}&track_name={}",
        percent_encode(&track.artist),
        percent_encode(&track.title)
    );
    if let Some(album) = &track.album {
        url.push_str(&format!("&album_name={}", percent_encode(album)));
    }
    if let Some(seconds) = track.seconds() {
        url.push_str(&format!("&duration={}", seconds.round() as i64));
    }
    url
}

/// Recordings by `track`'s artist and title.
pub fn search_url(track: &Track) -> String {
    format!(
        "{API}/search?artist_name={}&track_name={}",
        percent_encode(&track.artist),
        percent_encode(&track.title)
    )
}

/// One recording's lyrics as LRCLIB keeps them.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: u64,
    #[serde(default)]
    pub track_name: String,
    #[serde(default)]
    pub artist_name: String,
    pub duration: Option<f64>,
    #[serde(default)]
    pub instrumental: bool,
    pub plain_lyrics: Option<String>,
    pub synced_lyrics: Option<String>,
}

impl Record {
    fn has_words(&self) -> bool {
        let some = |t: &Option<String>| t.as_deref().is_some_and(|t| !t.trim().is_empty());
        some(&self.synced_lyrics) || some(&self.plain_lyrics)
    }

    /// Its timed and its plain words, each when it has them.
    pub fn words(&self) -> (Option<String>, Option<String>) {
        let text = |t: &Option<String>| t.clone().filter(|t| !t.trim().is_empty());
        (text(&self.synced_lyrics), text(&self.plain_lyrics))
    }
}

/// What `/api/get` answered: the record, or `None` for its 404.
pub fn parse_get(status: u16, body: &[u8]) -> Result<Option<Record>, String> {
    match status {
        404 => Ok(None),
        200 => serde_json::from_slice(body)
            .map(Some)
            .map_err(|e| format!("lrclib get json: {e}")),
        other => Err(format!("lrclib answered {other}")),
    }
}

/// The search hit that best stands for `track`: one with words (timed
/// above plain) or marked instrumental, by the same artist and title once
/// letter case and punctuation are set aside, and within
/// [`LENGTH_SLACK_SECS`] of its length when it has one, the closest first.
pub fn best_hit(body: &[u8], track: &Track) -> Result<Option<Record>, String> {
    let hits: Vec<Record> =
        serde_json::from_slice(body).map_err(|e| format!("lrclib search json: {e}"))?;
    let artist = folded(&track.artist);
    let title = folded(&track.title);
    let seconds = track.seconds();
    Ok(hits
        .into_iter()
        .filter(|hit| hit.has_words() || hit.instrumental)
        .filter(|hit| {
            folded(&hit.artist_name).contains(&artist) && folded(&hit.track_name) == title
        })
        .filter_map(|hit| {
            let off = match (seconds, hit.duration) {
                (Some(want), Some(have)) => (want - have).abs(),
                (Some(_), None) => return None,
                (None, _) => 0.0,
            };
            (off <= LENGTH_SLACK_SECS).then_some((off, hit))
        })
        .min_by(|(a_off, a), (b_off, b)| {
            let rank = |r: &Record| u8::from(r.synced_lyrics.is_none());
            rank(a).cmp(&rank(b)).then(a_off.total_cmp(b_off))
        })
        .map(|(_, hit)| hit))
}

/// Letters and digits only, lower-cased: "Don't Stop" and "dont stop" match.
fn folded(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn track() -> Track {
        Track::new(
            "Example Band feat. Guest",
            "Example Song",
            Some("Example Album"),
            Some(243_400),
        )
    }

    #[test]
    fn a_track_is_asked_for_without_its_featured_artists() {
        let t = track();
        assert_eq!(t.artist, "Example Band");
        assert_eq!(
            get_url(&t),
            "https://lrclib.net/api/get?artist_name=Example%20Band&track_name=Example%20Song\
             &album_name=Example%20Album&duration=243"
        );
        assert_eq!(Track::new("A", "Song (feat. B)", None, None).title, "Song");
        assert!(!Track::new("", "Song", None, None).askable());
    }

    #[test]
    fn an_exact_match_has_timed_and_plain_words() {
        let record = parse_get(200, &fixture("get.json"))
            .unwrap()
            .expect("found");
        let (synced, plain) = record.words();
        assert!(synced.unwrap().starts_with("[00:12.89] "));
        assert!(plain.unwrap().starts_with("First line"));
        assert_eq!(parse_get(404, &fixture("not_found.json")).unwrap(), None);
        assert!(parse_get(500, b"").is_err());
    }

    #[test]
    fn a_search_takes_the_closest_timed_recording_of_the_same_song() {
        let hit = best_hit(&fixture("search.json"), &track())
            .unwrap()
            .expect("a hit");
        // A live take and an outtake are other songs by title; the
        // single's plain-only copy is passed over for a timed one, and the
        // timed one 12 s shorter is too far off.
        assert_eq!(hit.id, 3);
        let unknown = Track::new("Someone Else", "Example Song", None, Some(243_000));
        assert_eq!(best_hit(&fixture("search.json"), &unknown).unwrap(), None);
    }
}
