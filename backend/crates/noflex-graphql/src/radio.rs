// SPDX-License-Identifier: AGPL-3.0-only
//
// Radios: queues that never end. A radio is a play queue whose source names
// how to find more, and the server adds the next few tracks whenever the
// player nears its end. Autoplay is the same for any queue that runs out,
// seeded from what just played. Every station keeps one artist from playing
// twice in a row and never repeats a track already in the queue.

use std::collections::{HashMap, HashSet};

use async_graphql::{Enum, InputObject, SimpleObject};
use noflex_core::{TagTarget, WorkId, WorkKind};
use noflex_storage::{
    RequestUser, Storage,
    domain::Work,
    query::{ListWorksQuery, MatchMode, SortOrder, WorkFacet, WorkRule, WorkRules},
};
use serde::{Deserialize, Serialize};

use crate::error::internal;

/// How many tracks a station adds at a time.
pub(crate) const BATCH: usize = 25;
/// A radio queue gets more once the player is this close to its end.
pub(crate) const REFILL_WITHIN: usize = 5;
/// How many tracks a station draws its picks from.
const CANDIDATES: u32 = 400;
/// How many picks pass before an artist may play again.
const ARTIST_GAP: usize = 3;

/// What a radio plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RadioKind {
    /// The library's favourites: what's played and rated most, mixed with
    /// what hasn't been heard in a while.
    Library,
    /// The seed artist and those who sound like them.
    Artist,
    /// Tracks like the seed track.
    Track,
    /// Albums like the seed album, each played whole.
    Album,
    /// Tracks carrying the `value` mood.
    Mood,
    /// Tracks carrying the `value` style.
    Style,
    /// Tracks carrying the `value` genre.
    Genre,
    /// Tracks from the decade starting in year `value`, like `1990`.
    Decade,
    /// Tracks from albums on the `value` record label, ignoring case.
    Label,
    /// A walk through music history from year `value` (or the oldest),
    /// a few tracks per year.
    TimeTravel,
    /// A blend of `seeds` (artists, albums or tracks) and what's like them:
    /// the mix builder's station. `value`, when set, keeps the blend to one
    /// mood, style, genre or decade, written `mood:chill`, `style:shoegaze`,
    /// `genre:rock` or `decade:1990`.
    Mix,
    /// The less-heard tracks of the artists the listener plays and loves:
    /// never an artist's most played, the rarer the likelier.
    DeepCuts,
    /// Whole albums picked at random, each in disc order, back to back.
    RandomAlbum,
}

/// A station to play.
#[derive(Debug, Clone, InputObject, SimpleObject, Serialize, Deserialize)]
#[graphql(input_name = "RadioInput", name = "Radio")]
pub struct RadioInput {
    pub kind: RadioKind,
    /// The artist, track or album it starts from.
    pub seed: Option<WorkId>,
    /// The mood, style or genre slug, or the decade's or start year.
    pub value: Option<String>,
    /// A mix's artists, albums or tracks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seeds: Option<Vec<WorkId>>,
}

/// Where a station is up to, kept in its queue's source between refills.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Progress {
    /// Time travel's next year.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
}

/// A queue's source when it's a station.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Station {
    pub radio: RadioInput,
    #[serde(default)]
    pub progress: Progress,
}

impl Station {
    /// The station a stored queue source names, if it names one.
    pub(crate) fn from_source(source: &serde_json::Value) -> Option<Self> {
        serde_json::from_value(source.get("radio")?.clone())
            .ok()
            .map(|radio| Self {
                radio,
                progress: source
                    .get("progress")
                    .and_then(|p| serde_json::from_value(p.clone()).ok())
                    .unwrap_or_default(),
            })
    }

    pub(crate) fn to_source(&self) -> serde_json::Value {
        serde_json::json!({ "radio": self.radio, "progress": self.progress })
    }
}

/// A small, seedable picker: radios are random, tests aren't.
pub(crate) struct Dice(u64);

impl Dice {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number in `0..1`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A candidate and how much it's wanted.
pub(crate) struct Candidate {
    pub track: Work,
    /// The album artist (or the album) it would repeat, for the artist gap.
    pub artist: Option<WorkId>,
    pub weight: f64,
}

/// Pick up to `n` of `candidates` by weight, never one in `exclude`, and
/// never an artist among the last [`ARTIST_GAP`] picks (counting
/// `recent_artists`, most recent last).
pub(crate) fn pick(
    mut candidates: Vec<Candidate>,
    n: usize,
    exclude: &HashSet<WorkId>,
    recent_artists: &[WorkId],
    dice: &mut Dice,
) -> Vec<WorkId> {
    candidates.retain(|c| !exclude.contains(&c.track.id) && c.weight > 0.0);
    let mut recent: Vec<WorkId> = recent_artists.to_vec();
    let mut out = Vec::new();
    while out.len() < n && !candidates.is_empty() {
        let blocked = |c: &Candidate| {
            c.artist
                .is_some_and(|a| recent.iter().rev().take(ARTIST_GAP).any(|r| *r == a))
        };
        // When every artist left has played lately, the gap gives way.
        let open: Vec<usize> = (0..candidates.len())
            .filter(|&i| !blocked(&candidates[i]))
            .collect();
        let pool: Vec<usize> = if open.is_empty() {
            (0..candidates.len()).collect()
        } else {
            open
        };
        let total: f64 = pool.iter().map(|&i| candidates[i].weight).sum();
        let mut roll = dice.unit() * total;
        let mut chosen = pool[pool.len() - 1];
        for &i in &pool {
            roll -= candidates[i].weight;
            if roll <= 0.0 {
                chosen = i;
                break;
            }
        }
        let picked = candidates.swap_remove(chosen);
        if let Some(artist) = picked.artist {
            recent.push(artist);
        }
        out.push(picked.track.id);
    }
    out
}

fn rule(facet: WorkFacet, value: &str) -> WorkRules {
    WorkRules {
        mode: MatchMode::All,
        rules: vec![WorkRule {
            facet,
            values: vec![value.to_string()],
            mode: MatchMode::Any,
        }],
        groups: vec![],
    }
}

/// Up to [`CANDIDATES`] visible tracks matching `rules` (all when `None`),
/// in `sort` order.
async fn tracks_matching(
    storage: &dyn Storage,
    user: RequestUser,
    rules: Option<WorkRules>,
    sort: SortOrder,
) -> async_graphql::Result<Vec<Work>> {
    Ok(storage
        .list_works(&ListWorksQuery {
            access_user_id: Some(user.user_id),
            kinds: vec![WorkKind::Track],
            rules,
            viewer: Some(user.user_id),
            recursive: true,
            sort,
            limit: CANDIDATES,
            ..Default::default()
        })
        .await
        .map_err(internal)?
        .items)
}

/// Weigh `tracks` by how loved they are: everyone's plays, softened, and
/// the listener's own rating and favourites. Tracks the listener hid are
/// left out: every station's candidates pass through here.
async fn weighed(
    storage: &dyn Storage,
    user: RequestUser,
    tracks: Vec<Work>,
    base: f64,
) -> async_graphql::Result<Vec<Candidate>> {
    let ids: Vec<WorkId> = tracks.iter().map(|t| t.id).collect();
    let plays = storage.play_counts(&ids).await.map_err(internal)?;
    let credits = storage.track_artists(&ids).await.map_err(internal)?;
    let mine = storage
        .work_user_data(user.user_id, &ids)
        .await
        .map_err(internal)?;
    Ok(tracks
        .into_iter()
        .filter(|track| !mine.get(&track.id).is_some_and(|d| d.hidden))
        .map(|track| {
            let played = plays.get(&track.id).copied().unwrap_or(0) as f64;
            let own = mine.get(&track.id);
            let rating = own
                .and_then(|d| d.rating)
                .map_or(1.0, |r| 0.5 + f64::from(r) / 10.0);
            let favourite = if own.is_some_and(|d| d.favorite) {
                1.5
            } else {
                1.0
            };
            // The first performer credited, else the album, is who mustn't
            // come round again too soon.
            let artist = credits
                .get(&track.id)
                .and_then(|c| c.first())
                .map(|c| c.artist)
                .or(track.parent_id);
            Candidate {
                artist,
                weight: base * (1.0 + played).ln_1p() * rating * favourite + 0.05,
                track,
            }
        })
        .collect())
}

/// The genre, style and mood tags of `works`, as rules any of which a
/// track may match: what "sounds like" means until the sonic analysis
/// says more.
async fn kindred_rules(
    storage: &dyn Storage,
    works: &[WorkId],
) -> async_graphql::Result<Option<WorkRules>> {
    let mut by_facet: HashMap<WorkFacet, HashSet<String>> = HashMap::new();
    for work in works {
        for assignment in storage
            .tag_assignments_for_target(TagTarget::Work(*work))
            .await
            .map_err(internal)?
        {
            let facet = match assignment.tag.namespace.as_str() {
                "genre" => WorkFacet::Genre,
                "style" => WorkFacet::Style,
                "mood" => WorkFacet::Mood,
                _ => continue,
            };
            by_facet
                .entry(facet)
                .or_default()
                .insert(assignment.tag.slug);
        }
    }
    if by_facet.is_empty() {
        return Ok(None);
    }
    Ok(Some(WorkRules {
        mode: MatchMode::Any,
        rules: by_facet
            .into_iter()
            .map(|(facet, values)| WorkRule {
                facet,
                values: values.into_iter().collect(),
                mode: MatchMode::Any,
            })
            .collect(),
        groups: vec![],
    }))
}

/// What a seed's tags are read from: itself, and a track's album, whose
/// genres the scanner records once for all its tracks.
fn seeds_of(work: &Work) -> Vec<WorkId> {
    let mut seeds = vec![work.id];
    if let Some(parent) = work.parent_id.filter(|_| work.kind == WorkKind::Track) {
        seeds.push(parent);
    }
    seeds
}

/// How many tracks near a sound a station considers.
const NEAREST: u32 = 200;

/// Tracks that sound like `seeds` together (tracks, albums or artists):
/// the nearest to the direction of their sonic vectors, weighed by how near
/// and how loved. `None` when none of them has been heard yet.
pub(crate) async fn sounds_like(
    storage: &dyn Storage,
    user: RequestUser,
    seeds: &[WorkId],
) -> async_graphql::Result<Option<Vec<Candidate>>> {
    let mut library = None;
    let mut namespace = None;
    let mut vectors = Vec::new();
    for seed in seeds.iter().take(16) {
        if let Some((lib, ns, vector)) = storage.sonic_vector(*seed).await.map_err(internal)? {
            // Vectors from different models can't be averaged.
            if namespace.as_ref().is_some_and(|n| *n != ns) {
                continue;
            }
            library.get_or_insert(lib);
            namespace.get_or_insert(ns);
            vectors.push(vector);
        }
    }
    let (Some(library), Some(namespace)) = (library, namespace) else {
        return Ok(None);
    };
    let Some(direction) =
        noflex_storage::music_sonic::mean_direction(vectors.iter().map(Vec::as_slice))
    else {
        return Ok(None);
    };
    near(storage, user, &[library], &namespace, &direction)
        .await
        .map(Some)
}

/// Tracks of `libraries` nearest `direction`, weighed by how near and how
/// loved.
pub(crate) async fn near(
    storage: &dyn Storage,
    user: RequestUser,
    libraries: &[noflex_core::LibraryId],
    namespace: &str,
    direction: &[f32],
) -> async_graphql::Result<Vec<Candidate>> {
    let scored = storage
        .sonic_search(libraries, namespace, direction, user.user_id, NEAREST)
        .await
        .map_err(internal)?;
    let closeness: HashMap<WorkId, f64> = scored
        .iter()
        .map(|(work, cos)| (work.id, ((f64::from(*cos) + 1.0) / 2.0).powi(6)))
        .collect();
    let tracks = scored.into_iter().map(|(work, _)| work).collect();
    let mut candidates = weighed(storage, user, tracks, 1.0).await?;
    for c in &mut candidates {
        c.weight *= closeness.get(&c.track.id).copied().unwrap_or(0.0);
    }
    Ok(candidates)
}

/// Tracks like `seeds` (tracks, albums or artists), weighed by how alike
/// and how loved: by their sound once it's been heard, else by the genre,
/// style and mood tags they share.
pub(crate) async fn similar_tracks(
    storage: &dyn Storage,
    user: RequestUser,
    seeds: &[WorkId],
) -> async_graphql::Result<Vec<Candidate>> {
    if let Some(candidates) = sounds_like(storage, user, seeds).await?
        && !candidates.is_empty()
    {
        return Ok(candidates);
    }
    let mut seed_ids = Vec::new();
    for work in storage.get_works(seeds).await.map_err(internal)? {
        seed_ids.extend(seeds_of(&work));
    }
    let rules = kindred_rules(storage, &seed_ids).await?;
    let tracks = tracks_matching(storage, user, rules, SortOrder::Random).await?;
    weighed(storage, user, tracks, 1.0).await
}

/// What a station is called on a player's "playing from".
pub(crate) async fn title(
    storage: &dyn Storage,
    radio: &RadioInput,
) -> async_graphql::Result<String> {
    let seed = match radio.seed {
        Some(id) => storage
            .get_work(id)
            .await
            .map_err(internal)?
            .map(|w| w.title),
        None => None,
    };
    let value = radio.value.clone().unwrap_or_default();
    Ok(match radio.kind {
        RadioKind::Library => "Library radio".to_string(),
        RadioKind::Artist | RadioKind::Track | RadioKind::Album => {
            format!("{} radio", seed.unwrap_or_default())
        }
        RadioKind::Mood | RadioKind::Style | RadioKind::Genre => {
            let namespace = match radio.kind {
                RadioKind::Mood => "mood",
                RadioKind::Style => "style",
                _ => "genre",
            };
            let name = match storage
                .tag_by_slug(namespace, &value)
                .await
                .map_err(internal)?
            {
                Some(tag) => tag.display,
                None => capitalised(&value),
            };
            format!("{name} radio")
        }
        // A label is named as its albums' tags write it, which the value is.
        RadioKind::Label => {
            format!("{value} radio")
        }
        RadioKind::Decade => format!("{value}s radio"),
        RadioKind::TimeTravel => "Time travel".to_string(),
        RadioKind::DeepCuts => "Deep cuts".to_string(),
        RadioKind::RandomAlbum => "Random albums".to_string(),
        RadioKind::Mix => {
            let seeds = radio.seeds.clone().unwrap_or_default();
            let names: Vec<String> = storage
                .get_works(&seeds[..seeds.len().min(3)])
                .await
                .map_err(internal)?
                .into_iter()
                .map(|w| w.title)
                .collect();
            let title = match names.len() {
                0 => "Mix".to_string(),
                n if seeds.len() > n => format!("{} and more", names.join(", ")),
                _ => names.join(", "),
            };
            match value.split_once(':') {
                Some((_, narrowed)) if radio.value.as_deref().and_then(blend_filter).is_some() => {
                    format!("{title} · {narrowed}")
                }
                _ => title,
            }
        }
    })
}

/// A slug as a name, for a station whose tag is gone: "trip-hop" is
/// "Trip hop".
fn capitalised(slug: &str) -> String {
    let words = slug.replace(['-', '_'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The next `n` tracks of `station` for `user`, none of `exclude`, after
/// `recent_artists`.
pub(crate) async fn next(
    storage: &dyn Storage,
    user: RequestUser,
    station: &mut Station,
    n: usize,
    exclude: &HashSet<WorkId>,
    recent_artists: &[WorkId],
    dice: &mut Dice,
) -> async_graphql::Result<Vec<WorkId>> {
    let radio = &station.radio;
    let value = radio.value.as_deref().unwrap_or_default();
    let candidates = match radio.kind {
        RadioKind::Library => {
            let tracks = tracks_matching(storage, user, None, SortOrder::Random).await?;
            weighed(storage, user, tracks, 1.0).await?
        }
        RadioKind::Mood => {
            let tracks = tracks_matching(
                storage,
                user,
                Some(rule(WorkFacet::Mood, value)),
                SortOrder::Random,
            )
            .await?;
            weighed(storage, user, tracks, 1.0).await?
        }
        RadioKind::Style => {
            let tracks = tracks_matching(
                storage,
                user,
                Some(rule(WorkFacet::Style, value)),
                SortOrder::Random,
            )
            .await?;
            weighed(storage, user, tracks, 1.0).await?
        }
        RadioKind::Genre => {
            let tracks = tracks_matching(
                storage,
                user,
                Some(rule(WorkFacet::Genre, value)),
                SortOrder::Random,
            )
            .await?;
            weighed(storage, user, tracks, 1.0).await?
        }
        RadioKind::Label => {
            let tracks = tracks_matching(
                storage,
                user,
                Some(rule(WorkFacet::Label, value)),
                SortOrder::Random,
            )
            .await?;
            weighed(storage, user, tracks, 1.0).await?
        }
        RadioKind::Decade => {
            let start: i32 = value.parse().unwrap_or(1990) / 10 * 10;
            let years = format!("{start}-{}", start + 9);
            let tracks = tracks_matching(
                storage,
                user,
                Some(rule(WorkFacet::Years, &years)),
                SortOrder::Random,
            )
            .await?;
            weighed(storage, user, tracks, 1.0).await?
        }
        RadioKind::TimeTravel => {
            return time_travel(storage, user, station, n, exclude, dice).await;
        }
        RadioKind::Album => {
            return album_radio(storage, user, station, exclude, dice).await;
        }
        RadioKind::RandomAlbum => {
            return random_album(storage, user, exclude).await;
        }
        RadioKind::DeepCuts => deep_cuts(storage, user).await?,
        RadioKind::Mix => {
            let seeds = radio.seeds.clone().unwrap_or_default();
            let mut candidates = similar_tracks(storage, user, &seeds).await?;
            // The seeds' own music is the heart of the mix.
            for work in storage.get_works(&seeds).await.map_err(internal)? {
                let own = match work.kind {
                    WorkKind::Artist => storage
                        .artist_top_tracks(work.id, user.user_id, 50)
                        .await
                        .map_err(internal)?,
                    WorkKind::Album => album_tracks(storage, user, work.id).await?,
                    _ => vec![work],
                };
                candidates.extend(weighed(storage, user, own, 2.0).await?);
            }
            match radio.value.as_deref().and_then(blend_filter) {
                Some(filter) => narrowed(storage, user, candidates, filter, n, exclude).await?,
                None => candidates,
            }
        }
        RadioKind::Artist | RadioKind::Track => {
            let Some(seed) = radio.seed else {
                return Ok(Vec::new());
            };
            let mut candidates = similar_tracks(storage, user, &[seed]).await?;
            // The seed's own music comes round now and then, not wall to wall.
            let own = match radio.kind {
                RadioKind::Artist => storage
                    .artist_top_tracks(seed, user.user_id, 50)
                    .await
                    .map_err(internal)?,
                _ => Vec::new(),
            };
            candidates.extend(weighed(storage, user, own, 0.5).await?);
            candidates
        }
    };
    Ok(pick(candidates, n, exclude, recent_artists, dice))
}

/// The rule a mix's `value` narrows it by: `mood:…`, `style:…`, `genre:…`
/// or `decade:YYYY`. `None` for anything else, which leaves the blend whole.
fn blend_filter(value: &str) -> Option<WorkRules> {
    let (facet, slug) = value.split_once(':')?;
    let slug = slug.trim();
    if slug.is_empty() {
        return None;
    }
    Some(match facet.trim() {
        "mood" => rule(WorkFacet::Mood, slug),
        "style" => rule(WorkFacet::Style, slug),
        "genre" => rule(WorkFacet::Genre, slug),
        "decade" => {
            let start = slug.parse::<i32>().ok()? / 10 * 10;
            rule(WorkFacet::Years, &format!("{start}-{}", start + 9))
        }
        _ => return None,
    })
}

/// `candidates` kept to those `filter` matches. When too few are left for a
/// batch, tracks matching it that aren't near the blend fill in, weighed
/// low, so a narrow mix plays on rather than running dry.
async fn narrowed(
    storage: &dyn Storage,
    user: RequestUser,
    mut candidates: Vec<Candidate>,
    filter: WorkRules,
    n: usize,
    exclude: &HashSet<WorkId>,
) -> async_graphql::Result<Vec<Candidate>> {
    let ids: Vec<WorkId> = candidates
        .iter()
        .map(|c| c.track.id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let matching: HashSet<WorkId> = storage
        .list_works(&ListWorksQuery {
            access_user_id: Some(user.user_id),
            kinds: vec![WorkKind::Track],
            rules: Some(filter.clone()),
            viewer: Some(user.user_id),
            within: Some(ids.clone()),
            recursive: true,
            limit: ids.len().max(1) as u32,
            ..Default::default()
        })
        .await
        .map_err(internal)?
        .items
        .into_iter()
        .map(|t| t.id)
        .collect();
    candidates.retain(|c| matching.contains(&c.track.id));
    let fresh = candidates
        .iter()
        .filter(|c| !exclude.contains(&c.track.id))
        .count();
    if fresh < n {
        let rest = tracks_matching(storage, user, Some(filter), SortOrder::Random).await?;
        let rest: Vec<Work> = rest
            .into_iter()
            .filter(|t| !matching.contains(&t.id))
            .collect();
        candidates.extend(weighed(storage, user, rest, 0.2).await?);
    }
    Ok(candidates)
}

/// Which of `tracks` `user` hid ("Don't play this").
pub(crate) async fn hidden_among(
    storage: &dyn Storage,
    user: RequestUser,
    tracks: &[WorkId],
) -> async_graphql::Result<HashSet<WorkId>> {
    Ok(storage
        .work_user_data(user.user_id, tracks)
        .await
        .map_err(internal)?
        .into_iter()
        .filter_map(|(id, data)| data.hidden.then_some(id))
        .collect())
}

/// An album's tracks the caller can see and hasn't hidden, in disc order.
async fn album_tracks(
    storage: &dyn Storage,
    user: RequestUser,
    album: WorkId,
) -> async_graphql::Result<Vec<Work>> {
    let tracks = storage
        .list_works(&ListWorksQuery {
            access_user_id: Some(user.user_id),
            parent: Some(album),
            kinds: vec![WorkKind::Track],
            sort: SortOrder::IndexAsc,
            limit: 200,
            ..Default::default()
        })
        .await
        .map_err(internal)?
        .items;
    let ids: Vec<WorkId> = tracks.iter().map(|t| t.id).collect();
    let hidden = hidden_among(storage, user, &ids).await?;
    Ok(tracks
        .into_iter()
        .filter(|t| !hidden.contains(&t.id))
        .collect())
}

/// A few tracks per year, oldest first, from where the station is up to.
async fn time_travel(
    storage: &dyn Storage,
    user: RequestUser,
    station: &mut Station,
    n: usize,
    exclude: &HashSet<WorkId>,
    dice: &mut Dice,
) -> async_graphql::Result<Vec<WorkId>> {
    const PER_YEAR: usize = 3;
    let mut year = station
        .progress
        .year
        .or_else(|| station.radio.value.as_deref().and_then(|v| v.parse().ok()));
    let mut out = Vec::new();
    // A handful of reads covers sparse decades without walking every year.
    for _ in 0..8 {
        if out.len() >= n {
            break;
        }
        let from = year.map_or_else(String::new, |y| format!("{y}-"));
        let rules = (!from.is_empty()).then(|| rule(WorkFacet::Years, &from));
        let tracks = tracks_matching(storage, user, rules, SortOrder::YearAsc).await?;
        let Some(first) = tracks.iter().find_map(|t| t.year) else {
            break;
        };
        let mut by_year: Vec<(i32, Vec<Work>)> = Vec::new();
        for track in tracks.into_iter().filter(|t| t.year.is_some()) {
            let y = track.year.unwrap_or(first);
            match by_year.last_mut() {
                Some((last, list)) if *last == y => list.push(track),
                _ => by_year.push((y, vec![track])),
            }
        }
        for (y, tracks) in by_year {
            if out.len() >= n {
                break;
            }
            let candidates = weighed(storage, user, tracks, 1.0).await?;
            out.extend(pick(candidates, PER_YEAR, exclude, &[], dice));
            year = Some(y + 1);
        }
    }
    station.progress.year = year;
    out.truncate(n);
    Ok(out)
}

/// How far back a listener's plays say whose music they love.
const DEEP_CUTS_LOOKBACK: time::Duration = time::Duration::days(365);
/// At most how many of an artist's most played tracks deep cuts pass over:
/// a third of what they have, up to this.
const SKIPPED_TOP_TRACKS: usize = 5;
/// How many of the listener's artists deep cuts digs into.
const DEEP_CUT_ARTISTS: usize = 20;

/// The listener's artists, by how much they play and love them, and each
/// one's tracks less their most played, weighed the rarer the likelier.
/// With no artist to go by, the library's least-heard tracks.
async fn deep_cuts(
    storage: &dyn Storage,
    user: RequestUser,
) -> async_graphql::Result<Vec<Candidate>> {
    let now = time::OffsetDateTime::now_utc();
    let heard = storage
        .listened_tracks(user.user_id, now - DEEP_CUTS_LOOKBACK, now, 500)
        .await
        .map_err(internal)?;
    let heard_ids: Vec<WorkId> = heard.iter().map(|l| l.track).collect();
    let credits = storage.track_artists(&heard_ids).await.map_err(internal)?;
    let mut love: HashMap<WorkId, f64> = HashMap::new();
    for listened in &heard {
        if let Some(main) = credits.get(&listened.track).and_then(|c| c.first()) {
            *love.entry(main.artist).or_default() += f64::from(listened.plays);
        }
    }
    let favourites = storage
        .list_works(&ListWorksQuery {
            access_user_id: Some(user.user_id),
            kinds: vec![WorkKind::Artist, WorkKind::Album, WorkKind::Track],
            favorite_for: Some(user.user_id),
            recursive: true,
            limit: 200,
            ..Default::default()
        })
        .await
        .map_err(internal)?
        .items;
    for work in favourites {
        let artist = match work.kind {
            WorkKind::Artist => Some(work.id),
            WorkKind::Album => work.parent_id,
            _ => storage
                .track_artists(&[work.id])
                .await
                .map_err(internal)?
                .get(&work.id)
                .and_then(|c| c.first())
                .map(|c| c.artist),
        };
        if let Some(artist) = artist {
            *love.entry(artist).or_default() += 5.0;
        }
    }
    let mut artists: Vec<(WorkId, f64)> = love.into_iter().collect();
    artists.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| a.0.into_uuid().cmp(&b.0.into_uuid()))
    });
    artists.truncate(DEEP_CUT_ARTISTS);
    if artists.is_empty() {
        let tracks = tracks_matching(storage, user, None, SortOrder::Random).await?;
        return rarest_first(storage, user, tracks, 1.0).await;
    }
    let mut candidates = Vec::new();
    for (artist, loved) in artists {
        // Most played first: the head is what everyone already knows.
        let tracks = storage
            .artist_top_tracks(artist, user.user_id, 500)
            .await
            .map_err(internal)?;
        let skipped = tracks.len().div_ceil(3).min(SKIPPED_TOP_TRACKS);
        let tracks: Vec<Work> = tracks.into_iter().skip(skipped).collect();
        candidates.extend(rarest_first(storage, user, tracks, loved.ln_1p()).await?);
    }
    Ok(candidates)
}

/// `tracks` weighed by how rarely anyone, the listener most of all, has
/// played them, times `base`; those the listener hid left out.
async fn rarest_first(
    storage: &dyn Storage,
    user: RequestUser,
    tracks: Vec<Work>,
    base: f64,
) -> async_graphql::Result<Vec<Candidate>> {
    let ids: Vec<WorkId> = tracks.iter().map(|t| t.id).collect();
    let plays = storage.play_counts(&ids).await.map_err(internal)?;
    let mine = storage
        .work_user_data(user.user_id, &ids)
        .await
        .map_err(internal)?;
    let credits = storage.track_artists(&ids).await.map_err(internal)?;
    Ok(tracks
        .into_iter()
        .filter(|track| !mine.get(&track.id).is_some_and(|d| d.hidden))
        .map(|track| {
            let everyone = plays.get(&track.id).copied().unwrap_or(0) as f64;
            let own = mine.get(&track.id).map_or(0.0, |d| d.play_count as f64);
            let artist = credits
                .get(&track.id)
                .and_then(|c| c.first())
                .map(|c| c.artist)
                .or(track.parent_id);
            Candidate {
                artist,
                weight: base / ((1.0 + everyone) * (1.0 + own).powi(2)),
                track,
            }
        })
        .collect())
}

/// How many albums a random album's roll is drawn from.
const RANDOM_ALBUMS: u32 = 20;

/// One album at random, whole and in disc order, that hasn't played in this
/// queue yet.
async fn random_album(
    storage: &dyn Storage,
    user: RequestUser,
    exclude: &HashSet<WorkId>,
) -> async_graphql::Result<Vec<WorkId>> {
    let albums = storage
        .list_works(&ListWorksQuery {
            access_user_id: Some(user.user_id),
            kinds: vec![WorkKind::Album],
            recursive: true,
            sort: SortOrder::Random,
            limit: RANDOM_ALBUMS,
            ..Default::default()
        })
        .await
        .map_err(internal)?
        .items;
    for album in albums {
        let ids: Vec<WorkId> = album_tracks(storage, user, album.id)
            .await?
            .iter()
            .map(|t| t.id)
            .collect();
        if !ids.is_empty() && !ids.iter().any(|id| exclude.contains(id)) {
            return Ok(ids);
        }
    }
    Ok(Vec::new())
}

/// One album like the seed's, whole, in disc order.
async fn album_radio(
    storage: &dyn Storage,
    user: RequestUser,
    station: &Station,
    exclude: &HashSet<WorkId>,
    dice: &mut Dice,
) -> async_graphql::Result<Vec<WorkId>> {
    let Some(seed) = station.radio.seed else {
        return Ok(Vec::new());
    };
    let candidates = similar_tracks(storage, user, &[seed]).await?;
    // An album is chosen through one of its tracks, so the more of it is
    // alike, the likelier it is.
    let mut albums: HashMap<WorkId, f64> = HashMap::new();
    for c in &candidates {
        if let Some(album) = c.track.parent_id.filter(|a| *a != seed) {
            *albums.entry(album).or_default() += c.weight;
        }
    }
    let mut albums: Vec<(WorkId, f64)> = albums.into_iter().collect();
    // A stable order, so the same roll picks the same album.
    albums.sort_by_key(|(id, _)| id.into_uuid());
    let total: f64 = albums.iter().map(|(_, w)| w).sum();
    let mut roll = dice.unit() * total;
    for (album, weight) in albums {
        roll -= weight;
        if roll > 0.0 {
            continue;
        }
        let tracks = album_tracks(storage, user, album).await?;
        let ids: Vec<WorkId> = tracks
            .iter()
            .map(|t| t.id)
            .filter(|id| !exclude.contains(id))
            .collect();
        if !ids.is_empty() {
            return Ok(ids);
        }
    }
    Ok(Vec::new())
}

/// A track `dj` would slip in after `playing`, none of `exclude`.
pub(crate) async fn dj_pick(
    storage: &dyn Storage,
    user: RequestUser,
    dj: noflex_storage::play_queue::GuestDj,
    playing: &Work,
    exclude: &HashSet<WorkId>,
    dice: &mut Dice,
) -> async_graphql::Result<Option<WorkId>> {
    use noflex_storage::play_queue::GuestDj;

    let mut candidates = match dj {
        GuestDj::Eclectic => {
            let tracks = tracks_matching(storage, user, None, SortOrder::Random).await?;
            weighed(storage, user, tracks, 1.0).await?
        }
        _ => similar_tracks(storage, user, &[playing.id]).await?,
    };
    match dj {
        GuestDj::Friendly | GuestDj::Eclectic => {}
        GuestDj::DeepCuts => {
            // The less a track's been played, the deeper the cut.
            let ids: Vec<WorkId> = candidates.iter().map(|c| c.track.id).collect();
            let plays = storage.play_counts(&ids).await.map_err(internal)?;
            for c in &mut candidates {
                let played = plays.get(&c.track.id).copied().unwrap_or(0) as f64;
                c.weight = 1.0 / (1.0 + played).powi(2);
            }
        }
        GuestDj::TimeMachine => {
            let Some(year) = playing.year else {
                return Ok(None);
            };
            candidates.retain(|c| c.track.year.is_some_and(|y| (y - year).abs() <= 3));
        }
    }
    Ok(pick(candidates, 1, exclude, &[], dice).into_iter().next())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(artist: WorkId) -> Work {
        let now = time::OffsetDateTime::now_utc();
        Work {
            id: WorkId::new(),
            kind: WorkKind::Track,
            parent_id: Some(artist),
            library_id: noflex_core::LibraryId::new(),
            title: String::new(),
            sort_title: String::new(),
            year: None,
            release_date: None,
            overview: None,
            external_ids: vec![],
            index_number: None,
            index_end: None,
            parent_index: None,
            metadata_status: noflex_core::MetadataStatus::Unconfirmed,
            tagline: None,
            original_title: None,
            community_rating: None,
            locked_fields: vec![],
            metadata_provider: None,
            scan_key: None,
            added_at: now,
            updated_at: now,
        }
    }

    fn candidates(artists: &[WorkId], per: usize) -> Vec<Candidate> {
        artists
            .iter()
            .flat_map(|a| {
                (0..per).map(|_| Candidate {
                    track: work(*a),
                    artist: Some(*a),
                    weight: 1.0,
                })
            })
            .collect()
    }

    #[test]
    fn an_artist_waits_their_turn_and_nothing_repeats() {
        let artists: Vec<WorkId> = (0..4).map(|_| WorkId::new()).collect();
        let pool = candidates(&artists, 5);
        let by_track: HashMap<WorkId, WorkId> = pool
            .iter()
            .map(|c| (c.track.id, c.artist.unwrap()))
            .collect();
        let picked = pick(pool, 12, &HashSet::new(), &[], &mut Dice::new(7));
        assert_eq!(picked.len(), 12);
        let unique: HashSet<_> = picked.iter().collect();
        assert_eq!(unique.len(), 12);
        for window in picked.windows(ARTIST_GAP + 1) {
            let mut seen = HashSet::new();
            for track in window {
                assert!(
                    seen.insert(by_track[track]),
                    "an artist repeated within the gap"
                );
            }
        }
    }

    #[test]
    fn excluded_tracks_never_come_back_and_the_gap_yields_when_it_must() {
        let only = WorkId::new();
        let pool = candidates(&[only], 3);
        let excluded: HashSet<WorkId> = [pool[0].track.id].into();
        let picked = pick(pool, 5, &excluded, &[only], &mut Dice::new(1));
        assert_eq!(picked.len(), 2, "one artist left: the gap gives way");
        assert!(!picked.iter().any(|t| excluded.contains(t)));
    }

    #[test]
    fn a_slug_without_its_tag_reads_as_a_name() {
        assert_eq!(capitalised("trip-hop"), "Trip hop");
        assert_eq!(capitalised("rock"), "Rock");
        assert_eq!(capitalised(""), "");
    }

    #[test]
    fn a_station_survives_its_queue_source() {
        let station = Station {
            radio: RadioInput {
                kind: RadioKind::TimeTravel,
                seed: None,
                value: Some("1965".into()),
                seeds: None,
            },
            progress: Progress { year: Some(1971) },
        };
        let back = Station::from_source(&station.to_source()).unwrap();
        assert_eq!(back.radio.kind, RadioKind::TimeTravel);
        assert_eq!(back.progress.year, Some(1971));
        assert!(Station::from_source(&serde_json::json!({ "album": "x" })).is_none());
    }
}
