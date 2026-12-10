// SPDX-License-Identifier: AGPL-3.0-only
//
// Mixes made for a listener from what they play: what they have on repeat,
// old favourites gone quiet, this time last year, a year in review, and
// stations for the genres and decade they listen to most. Each is either a
// fixed list of tracks or a station to start.

use std::{collections::HashMap, sync::Arc};

use async_graphql::{Context, Object, SimpleObject};
use noflex_core::{TagTarget, WorkId};
use noflex_storage::{RequestUser, Storage, domain::Work, music::Listened};
use time::{Duration, OffsetDateTime};

use crate::{
    access,
    error::internal,
    radio::{RadioInput, RadioKind},
};

/// One mix to offer.
#[derive(Debug, Clone, SimpleObject)]
pub struct MusicMix {
    /// Which mix this is, stable from day to day: for keying and remembering.
    pub key: String,
    pub title: String,
    pub subtitle: String,
    /// Up to four albums whose art stands for it.
    pub artwork: Vec<Work>,
    /// The station to play, through `createPlayQueue(source: { radio })`;
    /// null for a fixed list.
    pub radio: Option<RadioInput>,
    /// The tracks to play, through `createPlayQueue(source: { works })`;
    /// empty for a station.
    pub tracks: Vec<WorkId>,
}

/// Fewer tracks than this in a window isn't a mix.
const MIN_TRACKS: usize = 10;

/// What `user` played between `from` and `to`, most first, less what they
/// can no longer see or have hidden.
async fn window(
    storage: &dyn Storage,
    user: RequestUser,
    from: OffsetDateTime,
    to: OffsetDateTime,
    limit: u32,
) -> async_graphql::Result<Vec<Listened>> {
    let listened = storage
        .listened_tracks(user.user_id, from, to, limit)
        .await
        .map_err(internal)?;
    let ids: Vec<WorkId> = listened.iter().map(|l| l.track).collect();
    let visible = storage
        .accessible_work_ids(user.user_id, &ids)
        .await
        .map_err(internal)?;
    let hidden = crate::radio::hidden_among(storage, user, &ids).await?;
    Ok(listened
        .into_iter()
        .filter(|l| visible.contains(&l.track) && !hidden.contains(&l.track))
        .collect())
}

/// The albums of `tracks`, up to four, for a mix's art.
async fn artwork(storage: &dyn Storage, tracks: &[WorkId]) -> async_graphql::Result<Vec<Work>> {
    let mut albums = Vec::new();
    for track in storage.get_works(tracks).await.map_err(internal)? {
        if let Some(album) = track.parent_id
            && !albums.contains(&album)
        {
            albums.push(album);
            if albums.len() == 4 {
                break;
            }
        }
    }
    storage.get_works(&albums).await.map_err(internal)
}

fn station(kind: RadioKind, value: Option<String>) -> RadioInput {
    RadioInput {
        kind,
        seed: None,
        value,
        seeds: None,
    }
}

/// Fewer heard tracks than this, and listening has no shape to find.
const MIN_FOR_CLUSTERS: usize = 30;
/// A cluster with fewer members than this is noise, not a taste.
const MIN_CLUSTER: usize = 10;

/// Spherical k-means: `vectors` (unit length) into `k` groups by direction.
/// Seeded k-means++ from `seed`, so the same listening gives the same mixes.
fn clusters(vectors: &[Vec<f32>], k: usize, seed: u64) -> Vec<usize> {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    let mut state = seed | 1;
    let mut roll = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f32 / (1u64 << 53) as f32
    };
    let mut centroids: Vec<Vec<f32>> = vec![vectors[0].clone()];
    while centroids.len() < k {
        // Far from every centroid so far is likelier to start the next.
        let far: Vec<f32> = vectors
            .iter()
            .map(|v| {
                let nearest = centroids.iter().map(|c| dot(v, c)).fold(-1.0, f32::max);
                (1.0 - nearest).max(0.0).powi(2)
            })
            .collect();
        let total: f32 = far.iter().sum();
        if total <= 0.0 {
            break;
        }
        let mut at = roll() * total;
        let mut pick = vectors.len() - 1;
        for (i, d) in far.iter().enumerate() {
            at -= d;
            if at <= 0.0 {
                pick = i;
                break;
            }
        }
        centroids.push(vectors[pick].clone());
    }
    let mut assigned = vec![0; vectors.len()];
    for _ in 0..12 {
        for (i, v) in vectors.iter().enumerate() {
            assigned[i] = (0..centroids.len())
                .max_by(|&a, &b| dot(v, &centroids[a]).total_cmp(&dot(v, &centroids[b])))
                .unwrap_or(0);
        }
        for (c, centroid) in centroids.iter_mut().enumerate() {
            let members = vectors
                .iter()
                .zip(&assigned)
                .filter(|(_, a)| **a == c)
                .map(|(v, _)| v.as_slice());
            if let Some(mean) = noflex_storage::music_sonic::mean_direction(members) {
                *centroid = mean;
            }
        }
    }
    assigned
}

/// Mixes for the tastes in what the listener played lately: their heard
/// tracks grouped by sound, each group a station blending its most played,
/// named for the style or mood most of it shares.
async fn personal(
    storage: &dyn Storage,
    lately: &[Listened],
) -> async_graphql::Result<Vec<MusicMix>> {
    let mut heard = Vec::new();
    let mut namespace = None;
    for listened in lately.iter().take(300) {
        if let Some((_, ns, vector)) = storage
            .sonic_vector(listened.track)
            .await
            .map_err(internal)?
        {
            if namespace.get_or_insert_with(|| ns.clone()) != &ns {
                continue;
            }
            heard.push((*listened, vector));
        }
    }
    if heard.len() < MIN_FOR_CLUSTERS {
        return Ok(Vec::new());
    }
    let k = (heard.len() / MIN_FOR_CLUSTERS).clamp(2, 4);
    let vectors: Vec<Vec<f32>> = heard.iter().map(|(_, v)| v.clone()).collect();
    let assigned = clusters(&vectors, k, 42);
    let mut mixes = Vec::new();
    let mut titles = Vec::new();
    for cluster in 0..k {
        // Most played first: `lately` is in that order already.
        let members: Vec<WorkId> = heard
            .iter()
            .zip(&assigned)
            .filter(|(_, a)| **a == cluster)
            .map(|((l, _), _)| l.track)
            .collect();
        if members.len() < MIN_CLUSTER {
            continue;
        }
        let mut counts: HashMap<(String, String), u32> = HashMap::new();
        for track in members.iter().take(15) {
            for a in storage
                .tag_assignments_for_target(TagTarget::Work(*track))
                .await
                .map_err(internal)?
            {
                if matches!(a.tag.namespace.as_str(), "style" | "mood" | "genre") {
                    *counts.entry((a.tag.namespace, a.tag.display)).or_default() += 1;
                }
            }
        }
        let label = ["style", "genre", "mood"].iter().find_map(|ns| {
            counts
                .iter()
                .filter(|((n, display), _)| n == ns && !titles.contains(display))
                .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.1.cmp(&a.0.1)))
                .map(|((_, display), _)| display.clone())
        });
        let title = match label {
            Some(label) => {
                titles.push(label.clone());
                format!("{label} mix")
            }
            None => format!("Your mix {}", mixes.len() + 1),
        };
        let seeds: Vec<WorkId> = members.iter().take(5).copied().collect();
        mixes.push(MusicMix {
            key: format!("for-you-{}", noflex_core::slugify(&title)),
            title,
            subtitle: "Made from what you play".into(),
            artwork: artwork(storage, &seeds).await?,
            radio: Some(RadioInput {
                kind: RadioKind::Mix,
                seed: None,
                value: None,
                seeds: Some(seeds),
            }),
            tracks: Vec::new(),
        });
    }
    Ok(mixes)
}

#[derive(Default)]
pub(crate) struct MixesQuery;

#[Object]
impl MixesQuery {
    /// Mixes made from the caller's listening, freshest first, then the
    /// library's own radio. Read when Music's home opens.
    async fn music_mixes(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<MusicMix>> {
        let user = access::request_user(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?
            .as_ref();
        let now = OffsetDateTime::now_utc();
        let days = Duration::days;
        let mut mixes = Vec::new();
        let fixed = |key: &str, title: String, subtitle: &str, tracks: Vec<WorkId>| {
            (tracks.len() >= MIN_TRACKS)
                .then(|| (key.to_string(), title, subtitle.to_string(), tracks))
        };
        let mut lists = Vec::new();

        let recent = window(storage, user, now - days(30), now, 50).await?;
        lists.extend(fixed(
            "on-repeat",
            "On repeat".into(),
            "What you've played most lately",
            recent.iter().map(|l| l.track).collect(),
        ));

        let quiet = window(storage, user, now - days(90), now, 2000).await?;
        let older = window(storage, user, now - days(540), now - days(90), 200).await?;
        lists.extend(fixed(
            "rediscover",
            "Rediscover".into(),
            "Old favourites you haven't played in a while",
            older
                .iter()
                .map(|l| l.track)
                .filter(|t| !quiet.iter().any(|q| q.track == *t))
                .take(40)
                .collect(),
        ));

        let year_ago = now - days(365);
        let then = window(storage, user, year_ago - days(30), year_ago + days(30), 40).await?;
        lists.extend(fixed(
            "last-year",
            "This time last year".into(),
            "What you were playing a year ago",
            then.iter().map(|l| l.track).collect(),
        ));

        let last_year = now.year() - 1;
        if let (Ok(start), Ok(end)) = (
            time::Date::from_ordinal_date(last_year, 1),
            time::Date::from_ordinal_date(last_year + 1, 1),
        ) {
            let review = window(
                storage,
                user,
                start.midnight().assume_utc(),
                end.midnight().assume_utc(),
                50,
            )
            .await?;
            lists.extend(fixed(
                &format!("year-{last_year}"),
                format!("Your {last_year}"),
                "The year in what you played most",
                review.iter().map(|l| l.track).collect(),
            ));
        }

        for (key, title, subtitle, tracks) in lists {
            mixes.push(MusicMix {
                key,
                title,
                subtitle,
                artwork: artwork(storage, &tracks).await?,
                radio: None,
                tracks,
            });
        }

        // Stations for the genres and decade the listener plays most lately.
        let lately: Vec<WorkId> = quiet.iter().take(200).map(|l| l.track).collect();
        let works = storage.get_works(&lately).await.map_err(internal)?;
        let mut genres: HashMap<String, (String, u32)> = HashMap::new();
        let mut decades: HashMap<i32, u32> = HashMap::new();
        for work in &works {
            if let Some(year) = work.year {
                *decades.entry(year / 10 * 10).or_default() += 1;
            }
        }
        // Every track carries its file's genres, so the most played speak
        // for the rest.
        for work in works.iter().take(50) {
            for a in storage
                .tag_assignments_for_target(TagTarget::Work(work.id))
                .await
                .map_err(internal)?
            {
                if a.tag.namespace == "genre" {
                    genres
                        .entry(a.tag.slug.clone())
                        .or_insert((a.tag.display, 0))
                        .1 += 1;
                }
            }
        }
        let mut genres: Vec<_> = genres.into_iter().collect();
        genres.sort_by(|a, b| b.1.1.cmp(&a.1.1).then_with(|| a.0.cmp(&b.0)));
        for (slug, (display, _)) in genres.into_iter().take(3) {
            mixes.push(MusicMix {
                key: format!("genre-{slug}"),
                title: format!("{display} mix"),
                subtitle: "Because you've been listening to it".into(),
                artwork: Vec::new(),
                radio: Some(station(RadioKind::Genre, Some(slug))),
                tracks: Vec::new(),
            });
        }
        if let Some((decade, _)) = decades.into_iter().max_by_key(|(d, n)| (*n, -*d)) {
            mixes.push(MusicMix {
                key: format!("decade-{decade}"),
                title: format!("{decade}s mix"),
                subtitle: "The decade you play most".into(),
                artwork: Vec::new(),
                radio: Some(station(RadioKind::Decade, Some(decade.to_string()))),
                tracks: Vec::new(),
            });
        }
        mixes.extend(personal(storage, &quiet).await?);
        mixes.push(MusicMix {
            key: "library".into(),
            title: "Library radio".into(),
            subtitle: "The best of your collection".into(),
            artwork: Vec::new(),
            radio: Some(station(RadioKind::Library, None)),
            tracks: Vec::new(),
        });
        Ok(mixes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(v: [f32; 3]) -> Vec<f32> {
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter().map(|x| x / n).collect()
    }

    #[test]
    fn listening_splits_where_it_sounds_different() {
        let mut vectors = Vec::new();
        for i in 0..10 {
            let wobble = i as f32 * 0.01;
            vectors.push(unit([1.0, wobble, 0.0]));
            vectors.push(unit([0.0, wobble, 1.0]));
        }
        let assigned = clusters(&vectors, 2, 42);
        for pair in assigned.chunks(2) {
            assert_ne!(pair[0], pair[1], "the two sounds never share a mix");
        }
        let firsts: Vec<_> = assigned.iter().step_by(2).collect();
        assert!(
            firsts.windows(2).all(|w| w[0] == w[1]),
            "one sound is one mix"
        );
    }
}
