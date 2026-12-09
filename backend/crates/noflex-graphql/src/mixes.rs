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
    Ok(listened
        .into_iter()
        .filter(|l| visible.contains(&l.track))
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
