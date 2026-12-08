// SPDX-License-Identifier: AGPL-3.0-only
//
// TheIntroDB v4 request building, response parsing and pacing. Pure (ids
// and bytes in, plain structs out) so it is testable off-target against
// recorded and hand-written answers; the guest module maps these onto the
// WIT types and does the waiting.
//
// TheIntroDB keys every record by TheTVDB and resolves TMDb and IMDb ids
// server-side, so a TVDB id is the surest address. An episode's numbers
// only mean something in the numbering of the provider whose id goes with
// them, which `request` works out from the ids the edition carries.

use serde::{Deserialize, Serialize};

/// TheIntroDB v4 API root.
pub const API_BASE: &str = "https://api.theintrodb.org/v4";
/// Sent on every request so TheIntroDB can tell clients apart.
pub const USER_AGENT: &str = "NoFlex/0.0.1 (https://github.com/noflex-media/noflex)";
/// A media answer is a few hundred bytes; anything past this isn't one.
pub const MAX_BODY: usize = 1 << 20;
/// An answer with both an intro and credits rarely changes.
pub const COMPLETE_TTL_SECS: u32 = 24 * 3600;
/// A partial answer or a miss may fill in as people submit.
pub const PARTIAL_TTL_SECS: u32 = 6 * 3600;

const NANOS_PER_SEC: u64 = 1_000_000_000;
/// TheIntroDB's ceiling for anonymous lookups, per [`RATE_WINDOW_SECS`].
const ANONYMOUS_CEILING: u32 = 30;
const RATE_WINDOW_SECS: u64 = 10;
/// TheIntroDB reports its daily reset as 0 once the budget is spent.
const EXHAUSTED_USAGE_SECS: u32 = 3600;
/// Bounds a delay the server names to just over its daily window.
const MAX_DELAY_SECS: u32 = 25 * 3600;
/// Longest error text kept from a refusal.
const MAX_REASON: usize = 200;

// TheIntroDB's accepted id ranges; anything outside is refused with a 400.
const MAX_TVDB_ID: u64 = 100_000_000;
const MAX_TMDB_ID: u64 = 10_000_000;
const MAX_SEASON: u32 = 9999;
const MAX_EPISODE: u32 = 10_000;

/// The segment kinds TheIntroDB times, named after the WIT `segment-kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Recap,
    Intro,
    Credits,
    Preview,
}

/// External-id kinds the query can carry that TheIntroDB understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdKind {
    Tmdb,
    Tvdb,
    Imdb,
}

/// What the host asked about, stripped of the WIT types.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Season and episode for an episode; none for a film.
    pub episode: Option<(u32, u32)>,
    /// The work's own ids.
    pub ids: Vec<(IdKind, String)>,
    /// An episode's series' ids.
    pub series_ids: Vec<(IdKind, String)>,
    pub duration_ms: i64,
}

/// The id a request addresses the media by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Tvdb(u64),
    Tmdb(u64),
    Imdb(String),
}

/// Why a query can't be asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// No id TheIntroDB can address, or none that fits the numbering.
    NoId,
    Bad(String),
}

/// One `GET /media` lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub target: Target,
    pub episode: Option<(u32, u32)>,
    /// Whole seconds' worth, so files of one release a few milliseconds
    /// apart share a cached answer; TheIntroDB matches within five minutes.
    pub duration_ms: Option<i64>,
}

/// Whose numbering an episode's season and episode count in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Numbering {
    Tvdb,
    Tmdb,
    Unknown,
}

impl Request {
    /// The lookup for `query`.
    ///
    /// A film is addressed by its TVDB, then TMDb, then IMDb id. An
    /// episode by its series' id of the provider whose numbering it
    /// carries: TheTVDB's when the episode has a TVDB id, TMDb's when it
    /// has only a TMDb one, and otherwise the same preference as a film.
    ///
    /// # Errors
    /// [`Refusal::NoId`] when nothing addresses it; [`Refusal::Bad`] for
    /// numbers past TheIntroDB's range.
    pub fn new(query: &Query) -> Result<Self, Refusal> {
        let duration_ms = Some(query.duration_ms / 1000 * 1000).filter(|ms| *ms > 0);
        let Some((season, episode)) = query.episode else {
            let target = first_of(&query.ids, movie_target).ok_or(Refusal::NoId)?;
            return Ok(Self {
                target,
                episode: None,
                duration_ms,
            });
        };
        if season > MAX_SEASON || episode > MAX_EPISODE {
            return Err(Refusal::Bad(format!(
                "theintrodb: season {season} episode {episode} is out of range"
            )));
        }
        let has_episode_id = |want: IdKind, prefix: &str| {
            query
                .ids
                .iter()
                .any(|(kind, value)| *kind == want && episode_path(value, prefix).is_some())
        };
        let numbering = if has_episode_id(IdKind::Tvdb, "series") {
            Numbering::Tvdb
        } else if has_episode_id(IdKind::Tmdb, "tv") {
            Numbering::Tmdb
        } else {
            Numbering::Unknown
        };
        // The episode's own path names its series too, should the series'
        // ids be missing.
        let ids: Vec<&(IdKind, String)> = query.series_ids.iter().chain(&query.ids).collect();
        let tvdb = ids.iter().find_map(|(kind, value)| match kind {
            IdKind::Tvdb => series_number(value, "series", MAX_TVDB_ID),
            _ => None,
        });
        let tmdb = ids.iter().find_map(|(kind, value)| match kind {
            IdKind::Tmdb => series_number(value, "tv", MAX_TMDB_ID),
            _ => None,
        });
        let imdb = query
            .series_ids
            .iter()
            .find_map(|(kind, value)| (*kind == IdKind::Imdb).then(|| imdb_id(value)).flatten());
        let target = match numbering {
            Numbering::Tvdb => tvdb.map(Target::Tvdb).or(imdb.map(Target::Imdb)),
            Numbering::Tmdb => tmdb.map(Target::Tmdb).or(imdb.map(Target::Imdb)),
            Numbering::Unknown => tvdb
                .map(Target::Tvdb)
                .or(tmdb.map(Target::Tmdb))
                .or(imdb.map(Target::Imdb)),
        }
        .ok_or(Refusal::NoId)?;
        Ok(Self {
            target,
            episode: Some((season, episode)),
            duration_ms,
        })
    }

    /// The query string, `details` aside: what makes two lookups the same.
    fn params(&self) -> String {
        let mut params = match &self.target {
            Target::Tvdb(id) => format!("tvdb_id={id}"),
            Target::Tmdb(id) => format!("tmdb_id={id}"),
            Target::Imdb(id) => format!("imdb_id={id}"),
        };
        if let Some((season, episode)) = self.episode {
            params.push_str(&format!("&season={season}&episode={episode}"));
        }
        if let Some(ms) = self.duration_ms {
            params.push_str(&format!("&duration_ms={ms}"));
        }
        params
    }

    /// `details` adds each segment's confidence and the matched release's runtime.
    pub fn url(&self) -> String {
        format!("{API_BASE}/media?{}&details=true", self.params())
    }

    /// The host-storage key of this lookup's answer, well under its 256 bytes.
    pub fn cache_key(&self) -> String {
        format!("media/v1?{}", self.params())
    }
}

fn first_of(ids: &[(IdKind, String)], pick: fn(IdKind, &str) -> Option<Target>) -> Option<Target> {
    [IdKind::Tvdb, IdKind::Tmdb, IdKind::Imdb]
        .into_iter()
        .find_map(|want| {
            ids.iter()
                .filter(|(kind, _)| *kind == want)
                .find_map(|(kind, value)| pick(*kind, value))
        })
}

/// A film's id as the metadata plugins store it: TVDB `movie/{id}` (or
/// `movies/{id}`), TMDb `movie/{id}`, IMDb bare.
fn movie_target(kind: IdKind, value: &str) -> Option<Target> {
    let value = value.trim();
    match kind {
        IdKind::Tvdb => value
            .strip_prefix("movies/")
            .or_else(|| value.strip_prefix("movie/"))
            .and_then(|id| number(id, MAX_TVDB_ID))
            .map(Target::Tvdb),
        IdKind::Tmdb => value
            .strip_prefix("movie/")
            .and_then(|id| number(id, MAX_TMDB_ID))
            .map(Target::Tmdb),
        IdKind::Imdb => imdb_id(value).map(Target::Imdb),
    }
}

/// The series number in `{prefix}/{id}` or any path under it
/// (`series/81189/season/1/episode/2`).
fn series_number(value: &str, prefix: &str, max: u64) -> Option<u64> {
    let mut parts = value.trim().split('/');
    (parts.next()? == prefix).then_some(())?;
    number(parts.next()?, max)
}

/// The series id of a `{prefix}/{id}/season/{n}/episode/{m}` path.
fn episode_path(value: &str, prefix: &str) -> Option<u64> {
    match value.trim().split('/').collect::<Vec<_>>().as_slice() {
        [p, id, "season", _, "episode", _] if *p == prefix => id.parse().ok(),
        _ => None,
    }
}

fn number(value: &str, max: u64) -> Option<u64> {
    value.parse().ok().filter(|id| (1..=max).contains(id))
}

/// `tt` and seven or eight digits, as TheIntroDB accepts them.
fn imdb_id(value: &str) -> Option<String> {
    let value = value.trim();
    let digits = value.strip_prefix("tt")?;
    ((7..=8).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| value.to_string())
}

// ---- answers --------------------------------------------------------------

/// One range as TheIntroDB times it, checked: a recap or intro without a
/// start runs from the beginning, credits or a preview without an end run
/// to the end, and the rest is ordered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub kind: Kind,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub confidence: Option<f32>,
}

/// What TheIntroDB has for one edition, in WIT `segments-answer` shape.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Answer {
    pub segments: Vec<Segment>,
    pub absent: Vec<Kind>,
    pub matched_duration_ms: Option<i64>,
}

/// An answer as the cache keeps it, misses included.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cached {
    Found(Answer),
    NotFound,
}

impl Cached {
    pub fn ttl_secs(&self) -> u32 {
        let has = |kind| match self {
            Self::Found(answer) => answer.segments.iter().any(|s| s.kind == kind),
            Self::NotFound => false,
        };
        if has(Kind::Intro) && has(Kind::Credits) {
            COMPLETE_TTL_SECS
        } else {
            PARTIAL_TTL_SECS
        }
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        serde_json::to_vec(self).ok()
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
}

#[derive(Debug, Deserialize)]
struct RawSegment {
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    confidence: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct RawMedia {
    intro: Option<Vec<RawSegment>>,
    recap: Option<Vec<RawSegment>>,
    credits: Option<Vec<RawSegment>>,
    preview: Option<Vec<RawSegment>>,
    group_duration_ms: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
struct RawError {
    #[serde(default)]
    error: String,
    #[serde(default)]
    code: String,
}

enum Checked {
    Range(Segment),
    /// TheIntroDB's zero-length entry: the edition has none of this kind.
    None,
    Invalid,
}

fn check(kind: Kind, raw: &RawSegment) -> Checked {
    let confidence = raw
        .confidence
        .filter(|c| c.is_finite())
        .map(|c| c.clamp(0.0, 1.0) as f32);
    let (start, end) = (raw.start_ms, raw.end_ms);
    if start.is_some_and(|s| s < 0) || end.is_some_and(|e| e < 0) {
        return Checked::Invalid;
    }
    let range = |start_ms, end_ms| {
        Checked::Range(Segment {
            kind,
            start_ms,
            end_ms,
            confidence,
        })
    };
    match kind {
        // A null or 0 start is the beginning; a null or 0 end marks none.
        Kind::Recap | Kind::Intro => match (start.filter(|s| *s > 0), end.filter(|e| *e > 0)) {
            (None, None) => Checked::None,
            (Some(_), None) => Checked::Invalid,
            (None, Some(end)) => range(None, Some(end)),
            (Some(s), Some(e)) if e > s => range(Some(s), Some(e)),
            (Some(_), Some(_)) => Checked::Invalid,
        },
        // A null end is the end; a null or 0 start marks none, so a range
        // from 0:00 is an opening sequence, not end credits or a preview.
        Kind::Credits | Kind::Preview => match (start.filter(|s| *s > 0), end) {
            (None, None | Some(0)) => Checked::None,
            (None, Some(_)) => Checked::Invalid,
            (Some(s), None) => range(Some(s), None),
            (Some(s), Some(e)) if e > s => range(Some(s), Some(e)),
            (Some(_), Some(_)) => Checked::Invalid,
        },
    }
}

/// The checked ranges of one kind, earliest first, each starting after
/// the one before it ends: the WIT promises no overlaps.
fn ranges(kind: Kind, raw: &[RawSegment], answer: &mut Answer) {
    let mut found = Vec::new();
    let mut none = false;
    for entry in raw {
        match check(kind, entry) {
            Checked::Range(segment) => found.push(segment),
            Checked::None => none = true,
            Checked::Invalid => {}
        }
    }
    found.sort_by_key(|s| s.start_ms.unwrap_or(0));
    let mut end_of_last: Option<Option<i64>> = None;
    for segment in found {
        let overlaps = match end_of_last {
            None => false,
            // The one before runs to the end.
            Some(None) => true,
            Some(Some(end)) => segment.start_ms.unwrap_or(0) < end,
        };
        if !overlaps {
            end_of_last = Some(segment.end_ms);
            answer.segments.push(segment);
        }
    }
    // One "none" vote shouldn't hide what detection finds of an intro or
    // credits, which nearly every edition has; recaps and previews are
    // rarer, so the vote is worth passing on.
    if none && end_of_last.is_none() && matches!(kind, Kind::Recap | Kind::Preview) {
        answer.absent.push(kind);
    }
}

/// The answer in a `200` body; `None` when it carries no segment list at
/// all, as TheIntroDB's episode-list fallback doesn't.
///
/// # Errors
/// The body is not JSON of the media shape.
pub fn parse_media(body: &[u8]) -> Result<Option<Answer>, String> {
    let raw: RawMedia = serde_json::from_slice(body)
        .map_err(|e| format!("theintrodb: malformed media answer: {e}"))?;
    let lists = [
        (Kind::Recap, &raw.recap),
        (Kind::Intro, &raw.intro),
        (Kind::Credits, &raw.credits),
        (Kind::Preview, &raw.preview),
    ];
    if lists.iter().all(|(_, list)| list.is_none()) {
        return Ok(None);
    }
    let mut answer = Answer {
        matched_duration_ms: raw.group_duration_ms.filter(|ms| *ms > 0),
        ..Answer::default()
    };
    for (kind, list) in lists {
        if let Some(list) = list {
            ranges(kind, list, &mut answer);
        }
    }
    Ok(Some(answer))
}

// ---- statuses and limits --------------------------------------------------

/// What one response means for the call that made it.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Found(Answer),
    NotFound,
    /// The server's rate or daily limit: no lookup before `secs`.
    Limited(u32),
    /// This title's own daily limit; other titles may still be looked up.
    TitleLimited(u32),
    /// Cloudflare's HTML block page rather than an answer.
    Blocked,
    KeyRefused,
    /// A 5xx, worth retrying.
    ServerError(u16),
    /// A request TheIntroDB can't serve as asked (an episode TVDB doesn't
    /// have).
    BadRequest(String),
    Failed(String),
}

pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
}

fn header_number(headers: &[(String, String)], name: &str) -> Option<i64> {
    header(headers, name)?.parse().ok()
}

fn is_json(headers: &[(String, String)], body: &[u8]) -> bool {
    match header(headers, "content-type") {
        Some(ct) => ct.to_ascii_lowercase().contains("json"),
        None => body.trim_ascii_start().first() == Some(&b'{'),
    }
}

fn reason(body: &[u8]) -> String {
    let error = serde_json::from_slice::<RawError>(body)
        .map(|e| e.error)
        .unwrap_or_default();
    error.chars().take(MAX_REASON).collect()
}

/// What a response of `status` with `headers` and `body` means.
pub fn classify(status: u16, headers: &[(String, String)], body: &[u8]) -> Outcome {
    if body.len() > MAX_BODY {
        return Outcome::Failed("theintrodb: answer larger than 1 MiB".into());
    }
    match status {
        200 => match parse_media(body) {
            Ok(Some(answer)) => Outcome::Found(answer),
            Ok(None) => Outcome::NotFound,
            Err(e) => Outcome::Failed(e),
        },
        // `no_submissions`, `episode_not_found` and `media_not_found` all
        // come as JSON; anything else is the endpoint itself gone.
        404 if is_json(headers, body) => Outcome::NotFound,
        404 => Outcome::Failed("theintrodb: the lookup endpoint answered 404".into()),
        429 => {
            let code = serde_json::from_slice::<RawError>(body)
                .map(|e| e.code)
                .unwrap_or_default();
            if code == "specific_media_usage_limit_exceeded" {
                Outcome::TitleLimited(title_delay(headers))
            } else {
                Outcome::Limited(retry_delay(headers))
            }
        }
        401 => Outcome::KeyRefused,
        403 if !is_json(headers, body) => Outcome::Blocked,
        400 | 422 => Outcome::BadRequest(reason(body)),
        500..=599 => Outcome::ServerError(status),
        _ => Outcome::Failed(format!("theintrodb answered {status}: {}", reason(body))),
    }
}

fn seconds(value: Option<i64>) -> u32 {
    value
        .filter(|s| *s > 0)
        .map_or(0, |s| s.min(i64::from(MAX_DELAY_SECS)) as u32)
}

/// How long a general `429` asks to wait: `Retry-After`, or the reset of
/// whichever window is spent. A spent daily budget reports its reset as
/// 0, so that waits an hour.
pub fn retry_delay(headers: &[(String, String)]) -> u32 {
    let mut after = seconds(header_number(headers, "retry-after"));
    for prefix in ["x-usagelimit-", "x-ratelimit-"] {
        let remaining = header_number(headers, &format!("{prefix}remaining"));
        if remaining.is_some_and(|r| r > 0) {
            continue;
        }
        let mut reset = seconds(header_number(headers, &format!("{prefix}reset")));
        if reset == 0 && prefix == "x-usagelimit-" && remaining == Some(0) {
            reset = EXHAUSTED_USAGE_SECS;
        }
        after = after.max(reset);
    }
    if after == 0 { 10 } else { after }
}

/// How long one title's spent daily budget asks to wait.
fn title_delay(headers: &[(String, String)]) -> u32 {
    let after = seconds(header_number(headers, "retry-after")).max(seconds(header_number(
        headers,
        "x-usagelimit-specificmedia-reset",
    )));
    if after == 0 {
        EXHAUSTED_USAGE_SECS
    } else {
        after
    }
}

/// The wait any response's headers impose on the next lookup: the daily
/// budget spent, though this one still answered.
pub fn exhausted_for(headers: &[(String, String)]) -> Option<u32> {
    (header_number(headers, "x-usagelimit-remaining") == Some(0)).then(|| {
        match seconds(header_number(headers, "x-usagelimit-reset")) {
            0 => EXHAUSTED_USAGE_SECS,
            reset => reset,
        }
    })
}

/// The per-window lookup ceiling a response reports.
pub fn ceiling(headers: &[(String, String)]) -> Option<u32> {
    header_number(headers, "x-ratelimit-limit")
        .filter(|limit| *limit > 0)
        .and_then(|limit| u32::try_from(limit).ok())
}

/// Lookup pacing as a generic cell rate: a burst of a sixth of the
/// window's ceiling, then a steady four fifths of it, so a fifth stays in
/// reserve for whatever else shares this server's address. Shared by
/// every call on the (single-threaded) instance.
#[derive(Debug, Clone)]
pub struct Bucket {
    interval_ns: u64,
    tolerance_ns: u64,
    /// The theoretical arrival time of the next lookup.
    tat_ns: u64,
    hold_until_ns: u64,
}

impl Default for Bucket {
    fn default() -> Self {
        let mut bucket = Self {
            interval_ns: 0,
            tolerance_ns: 0,
            tat_ns: 0,
            hold_until_ns: 0,
        };
        bucket.follow(ANONYMOUS_CEILING);
        bucket
    }
}

impl Bucket {
    /// Paces to `ceiling` lookups per window: 2.4 a second with bursts of
    /// 5 for the anonymous 30, more once a key raises it.
    pub fn follow(&mut self, ceiling: u32) {
        let ceiling = u64::from(ceiling.max(1));
        self.interval_ns = (RATE_WINDOW_SECS * NANOS_PER_SEC * 5 / (ceiling * 4)).max(1);
        self.tolerance_ns = (ceiling / 6).saturating_sub(1) * self.interval_ns;
    }

    /// Reserves the next lookup at or after `now_ns`, returning when to
    /// send it. `Err(secs)` when that is more than `max_wait_ns` away;
    /// nothing is reserved then.
    pub fn reserve(&mut self, now_ns: u64, max_wait_ns: u64) -> Result<u64, u32> {
        let earliest = now_ns.max(self.hold_until_ns);
        let tat = self.tat_ns.max(earliest);
        let send = earliest.max(tat.saturating_sub(self.tolerance_ns));
        let wait = send - now_ns;
        if wait > max_wait_ns {
            return Err(wait.div_ceil(NANOS_PER_SEC).try_into().unwrap_or(u32::MAX));
        }
        self.tat_ns = tat + self.interval_ns;
        Ok(send)
    }

    /// No lookup before `secs` from `now_ns`.
    pub fn hold(&mut self, now_ns: u64, secs: u32) {
        let until = now_ns.saturating_add(u64::from(secs) * NANOS_PER_SEC);
        self.hold_until_ns = self.hold_until_ns.max(until);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOVIE: &[u8] = include_bytes!("../fixtures/movie.json");
    const EPISODE: &[u8] = include_bytes!("../fixtures/episode_nulls.json");
    const ABSENT: &[u8] = include_bytes!("../fixtures/episode_absent.json");
    const EPISODE_LIST: &[u8] = include_bytes!("../fixtures/episode_list.json");

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn json() -> Vec<(String, String)> {
        headers(&[("Content-Type", "application/json; charset=utf-8")])
    }

    fn ids(pairs: &[(IdKind, &str)]) -> Vec<(IdKind, String)> {
        pairs.iter().map(|(k, v)| (*k, v.to_string())).collect()
    }

    fn segment(kind: Kind, start: Option<i64>, end: Option<i64>, c: f32) -> Segment {
        Segment {
            kind,
            start_ms: start,
            end_ms: end,
            confidence: Some(c),
        }
    }

    #[test]
    fn a_film_has_every_kind_and_its_release_runtime() {
        let Outcome::Found(answer) = classify(200, &json(), MOVIE) else {
            panic!("not found");
        };
        assert_eq!(
            answer.segments,
            vec![
                segment(Kind::Recap, Some(25_000), Some(134_000), 0.5),
                segment(Kind::Intro, None, Some(23_000), 0.9),
                segment(Kind::Credits, Some(7_801_777), Some(8_371_111), 0.8),
                segment(Kind::Credits, Some(8_408_000), None, 0.6),
                segment(Kind::Preview, Some(8_380_000), Some(8_400_000), 0.4),
            ]
        );
        assert!(answer.absent.is_empty());
        assert_eq!(answer.matched_duration_ms, Some(8_460_000));
        assert_eq!(Cached::Found(answer).ttl_secs(), COMPLETE_TTL_SECS);
    }

    #[test]
    fn recorded_answers_parse() {
        let episode =
            parse_media(include_bytes!("../fixtures/recorded_tvdb_81189_s1e1.json")).unwrap();
        let episode = episode.unwrap();
        assert_eq!(episode.matched_duration_ms, Some(3_500_000));
        assert_eq!(
            episode.segments.iter().map(|s| s.kind).collect::<Vec<_>>(),
            [Kind::Intro, Kind::Credits]
        );
        assert_eq!(episode.segments[1].end_ms, None);
        let film = parse_media(include_bytes!("../fixtures/recorded_tmdb_603.json")).unwrap();
        let film = film.unwrap();
        assert_eq!(film.segments[0].start_ms, None);
        assert_eq!(film.segments[0].end_ms, Some(40_000));
        assert_eq!(film.matched_duration_ms, Some(8_178_000));
    }

    #[test]
    fn an_episode_reads_nulls_as_its_ends_and_drops_what_cant_be() {
        let answer = parse_media(EPISODE).unwrap().unwrap();
        assert_eq!(
            answer.segments,
            vec![
                // A 0 start is the beginning, like a null one.
                segment(Kind::Intro, None, Some(52_000), 0.87),
                // Reversed and overlapping intros are dropped.
                segment(Kind::Intro, Some(600_000), Some(640_000), 0.3),
                segment(Kind::Credits, Some(1_330_000), None, 0.7),
            ]
        );
        // The preview from 0:00 is dropped, and isn't a vote of none.
        assert!(answer.absent.is_empty());
        assert_eq!(answer.matched_duration_ms, None);
        assert_eq!(Cached::Found(answer).ttl_secs(), COMPLETE_TTL_SECS);
    }

    #[test]
    fn zero_length_entries_are_absent_only_for_recaps_and_previews() {
        let answer = parse_media(ABSENT).unwrap().unwrap();
        assert_eq!(answer.absent, vec![Kind::Recap, Kind::Preview]);
        assert_eq!(
            answer.segments,
            vec![segment(Kind::Intro, Some(5_000), Some(35_000), 1.0)]
        );
        let cached = Cached::Found(answer);
        assert_eq!(cached.ttl_secs(), PARTIAL_TTL_SECS, "no credits");
        assert_eq!(Cached::decode(&cached.encode().unwrap()), Some(cached));
    }

    #[test]
    fn misses_are_not_found() {
        for code in ["no_submissions", "episode_not_found", "media_not_found"] {
            let body = format!(r#"{{"error": "nothing here", "code": "{code}"}}"#);
            assert_eq!(classify(404, &json(), body.as_bytes()), Outcome::NotFound);
        }
        assert_eq!(classify(200, &json(), EPISODE_LIST), Outcome::NotFound);
        assert_eq!(
            classify(200, &json(), br#"{"tvdb_id": 1, "type": "movie"}"#),
            Outcome::NotFound
        );
        assert!(matches!(
            classify(404, &headers(&[("content-type", "text/html")]), b"<html>"),
            Outcome::Failed(_)
        ));
        assert_eq!(Cached::NotFound.ttl_secs(), PARTIAL_TTL_SECS);
    }

    #[test]
    fn limits_say_how_long_to_wait() {
        let body = br#"{"error": "Too Many Requests"}"#;
        let burst = headers(&[
            ("X-RateLimit-Limit", "30"),
            ("X-RateLimit-Remaining", "0"),
            ("X-RateLimit-Reset", "7"),
            ("X-UsageLimit-Remaining", "4000"),
            ("X-UsageLimit-Reset", "0"),
        ]);
        assert_eq!(classify(429, &burst, body), Outcome::Limited(7));
        let daily = headers(&[
            ("X-RateLimit-Remaining", "25"),
            ("X-UsageLimit-Remaining", "0"),
            ("X-UsageLimit-Reset", "0"),
        ]);
        let body = br#"{"error": "Usage limit exceeded", "code": "usage_limit_exceeded"}"#;
        assert_eq!(classify(429, &daily, body), Outcome::Limited(3600));
        let named = headers(&[("Retry-After", "120"), ("X-RateLimit-Remaining", "3")]);
        assert_eq!(classify(429, &named, body), Outcome::Limited(120));
        assert_eq!(classify(429, &[], b""), Outcome::Limited(10));

        let title = br#"{"error": "x", "code": "specific_media_usage_limit_exceeded"}"#;
        let reset = headers(&[("X-UsageLimit-SpecificMedia-Reset", "5000")]);
        assert_eq!(classify(429, &reset, title), Outcome::TitleLimited(5000));
        assert_eq!(classify(429, &[], title), Outcome::TitleLimited(3600));

        assert_eq!(exhausted_for(&daily), Some(3600));
        assert_eq!(exhausted_for(&burst), None);
        assert_eq!(ceiling(&burst), Some(30));
        assert_eq!(ceiling(&[]), None);
    }

    #[test]
    fn other_statuses_map_to_what_the_host_can_act_on() {
        let html = headers(&[("Content-Type", "text/html"), ("CF-Ray", "abc")]);
        assert_eq!(
            classify(403, &html, b"<html>blocked</html>"),
            Outcome::Blocked
        );
        assert_eq!(classify(401, &json(), b"{}"), Outcome::KeyRefused);
        assert_eq!(classify(503, &html, b""), Outcome::ServerError(503));
        assert_eq!(
            classify(
                400,
                &json(),
                br#"{"error": "The \"dvd\" mapping is not available"}"#
            ),
            Outcome::BadRequest("The \"dvd\" mapping is not available".into())
        );
        assert!(matches!(
            classify(200, &json(), b"not json"),
            Outcome::Failed(_)
        ));
        let huge = vec![b' '; MAX_BODY + 1];
        assert!(matches!(classify(200, &json(), &huge), Outcome::Failed(_)));
    }

    #[test]
    fn films_prefer_tvdb_then_tmdb_then_imdb() {
        let film = |pairs: &[(IdKind, &str)]| {
            Request::new(&Query {
                ids: ids(pairs),
                duration_ms: 8_160_123,
                ..Query::default()
            })
        };
        let all = film(&[
            (IdKind::Imdb, "tt0133093"),
            (IdKind::Tmdb, "movie/603"),
            (IdKind::Tvdb, "movie/169"),
        ])
        .unwrap();
        assert_eq!(all.target, Target::Tvdb(169));
        assert_eq!(
            all.url(),
            "https://api.theintrodb.org/v4/media?tvdb_id=169&duration_ms=8160000&details=true"
        );
        assert_eq!(all.cache_key(), "media/v1?tvdb_id=169&duration_ms=8160000");
        assert_eq!(
            film(&[(IdKind::Imdb, "tt0133093"), (IdKind::Tmdb, "movie/603")])
                .unwrap()
                .target,
            Target::Tmdb(603)
        );
        assert_eq!(
            film(&[(IdKind::Imdb, "tt0133093"), (IdKind::Tmdb, "tv/603")])
                .unwrap()
                .target,
            Target::Imdb("tt0133093".into())
        );
        assert_eq!(film(&[(IdKind::Imdb, "nm0000206")]), Err(Refusal::NoId));
        assert_eq!(film(&[(IdKind::Tvdb, "movies/0")]), Err(Refusal::NoId));
    }

    #[test]
    fn episodes_use_the_series_id_of_their_numbering() {
        let series = ids(&[
            (IdKind::Tmdb, "tv/1399"),
            (IdKind::Tvdb, "series/121361"),
            (IdKind::Imdb, "tt0944947"),
        ]);
        let episode = |own: &[(IdKind, &str)]| {
            Request::new(&Query {
                episode: Some((1, 2)),
                ids: ids(own),
                series_ids: series.clone(),
                duration_ms: 0,
            })
        };
        // Matched by TheTVDB, or numbered no one says how: TVDB.
        let tvdb = episode(&[(IdKind::Tvdb, "series/121361/season/1/episode/2")]).unwrap();
        assert_eq!(
            tvdb.url(),
            "https://api.theintrodb.org/v4/media?tvdb_id=121361&season=1&episode=2&details=true"
        );
        assert_eq!(episode(&[]).unwrap().target, Target::Tvdb(121361));
        // Matched by TMDb alone: its numbers are TMDb's.
        let tmdb = episode(&[
            (IdKind::Tmdb, "tv/1399/season/1/episode/2"),
            (IdKind::Imdb, "tt1668746"),
        ])
        .unwrap();
        assert_eq!(tmdb.target, Target::Tmdb(1399));
        // The episode's own path names its series when the series' ids don't.
        let from_path = Request::new(&Query {
            episode: Some((0, 3)),
            ids: ids(&[(IdKind::Tmdb, "tv/1399/season/0/episode/3")]),
            ..Query::default()
        })
        .unwrap();
        assert_eq!(from_path.target, Target::Tmdb(1399));
        assert_eq!(from_path.episode, Some((0, 3)), "season 0 is specials");
        let only_imdb = Request::new(&Query {
            episode: Some((2, 1)),
            series_ids: ids(&[(IdKind::Imdb, "tt0944947")]),
            ..Query::default()
        })
        .unwrap();
        assert_eq!(only_imdb.target, Target::Imdb("tt0944947".into()));
        assert!(matches!(
            Request::new(&Query {
                episode: Some((10_000, 1)),
                series_ids: series.clone(),
                ..Query::default()
            }),
            Err(Refusal::Bad(_))
        ));
    }

    #[test]
    fn the_bucket_bursts_then_paces_and_holds() {
        const S: u64 = NANOS_PER_SEC;
        let mut bucket = Bucket::default();
        let now = 100 * S;
        for _ in 0..5 {
            assert_eq!(bucket.reserve(now, 10 * S), Ok(now));
        }
        // Then 2.4 a second: 30 per 10 s with a fifth kept back.
        let sixth = bucket.reserve(now, 10 * S).unwrap();
        assert_eq!(sixth - now, 10 * S * 5 / 120);
        assert_eq!(bucket.reserve(now, 0), Err(1));

        let mut held = Bucket::default();
        held.hold(now, 60);
        assert_eq!(held.reserve(now, 10 * S), Err(60));
        assert_eq!(held.reserve(now + 60 * S, 0), Ok(now + 60 * S));

        let mut keyed = Bucket::default();
        keyed.follow(120);
        for _ in 0..20 {
            assert_eq!(keyed.reserve(now, 0), Ok(now));
        }
        assert!(keyed.reserve(now, 0).is_err());
    }
}
