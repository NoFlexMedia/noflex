// SPDX-License-Identifier: AGPL-3.0-only
//
// A listener's own music stats, read from their listen log: one row per
// track heard to its end. Each listener sees only their own; the server's
// viewing stats for administrators are `stats.rs`.

use std::{collections::HashMap, sync::Arc};

use async_graphql::{ComplexObject, Context, SimpleObject};
use noflex_core::{TagId, WorkId};
use noflex_storage::{
    RequestUser, Storage,
    domain::{Tag, Work},
};
use time::{Duration, OffsetDateTime, Time};

use crate::{access, error::gql_err, stats::StatsRange};

/// A work a listener heard in the window, and how much.
#[derive(SimpleObject, Debug, Clone)]
pub struct ListenedWork {
    pub work: Work,
    pub listens: u32,
    pub listened_ms: i64,
}

/// A genre a listener heard in the window, and how much: a listen counts
/// once for each genre its track or album carries.
#[derive(SimpleObject, Debug, Clone)]
#[graphql(complex)]
pub struct ListenedGenre {
    #[graphql(skip)]
    pub tag_id: TagId,
    pub listens: u32,
    pub listened_ms: i64,
}

#[ComplexObject]
impl ListenedGenre {
    /// The `genre` tag; null once it's gone.
    async fn tag(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Tag>> {
        storage(ctx)?.get_tag(self.tag_id).await.map_err(gql_err)
    }
}

/// One day of listening, in the asked offset.
#[derive(SimpleObject, Debug, Clone, PartialEq, Eq)]
pub struct ListeningDay {
    /// The day's start, in the asked offset.
    pub start: OffsetDateTime,
    pub listens: u32,
    pub listened_ms: i64,
}

/// What a listener heard in a window: how much, what most, and day by day.
#[derive(SimpleObject, Debug, Clone)]
pub struct ListeningStats {
    /// Tracks heard to their end.
    pub listens: u32,
    /// How long they listened in all.
    pub listened_ms: i64,
    /// By each track's first credited performer, most listens first.
    pub top_artists: Vec<ListenedWork>,
    pub top_albums: Vec<ListenedWork>,
    pub top_tracks: Vec<ListenedWork>,
    pub top_genres: Vec<ListenedGenre>,
    /// Every day of the window in order, empty ones included; all time
    /// starts at the first listen's day.
    pub days: Vec<ListeningDay>,
}

/// The caller's own listening over `period`; `myListeningStats`.
pub(crate) async fn my_listening_stats(
    ctx: &Context<'_>,
    period: StatsRange,
    utc_offset_minutes: Option<i32>,
    top: Option<u32>,
) -> async_graphql::Result<ListeningStats> {
    let user = access::request_user(ctx)?;
    let storage = storage(ctx)?;
    let offset = crate::stats::offset_from_minutes(utc_offset_minutes)?;
    let now = OffsetDateTime::now_utc().to_offset(offset);
    let from = period.start(now);
    let to = now + Duration::seconds(1);
    let top = top.unwrap_or(10).clamp(1, 50);
    let listens = storage
        .music_listens(user.user_id, from, to)
        .await
        .map_err(gql_err)?;
    let tops = storage
        .listening_tops(user.user_id, from, to, top * 2)
        .await
        .map_err(gql_err)?;

    let day = |at: OffsetDateTime| at.to_offset(offset).replace_time(Time::MIDNIGHT);
    let mut by_day: HashMap<OffsetDateTime, (u32, i64)> = HashMap::new();
    for listen in &listens {
        let entry = by_day.entry(day(listen.listened_at)).or_default();
        entry.0 += 1;
        entry.1 += listen.listened_ms;
    }
    let mut days = Vec::new();
    let first = from.or_else(|| listens.first().map(|l| l.listened_at));
    if let Some(first) = first {
        let mut at = day(first);
        while at <= now {
            let (listens, listened_ms) = by_day.get(&at).copied().unwrap_or_default();
            days.push(ListeningDay {
                start: at,
                listens,
                listened_ms,
            });
            at += Duration::days(1);
        }
    }

    let top = top as usize;
    Ok(ListeningStats {
        listens: u32::try_from(listens.len()).unwrap_or(u32::MAX),
        listened_ms: listens.iter().map(|l| l.listened_ms).sum(),
        top_artists: visible(storage, user, &tops.artists, top).await?,
        top_albums: visible(storage, user, &tops.albums, top).await?,
        top_tracks: visible(storage, user, &tops.tracks, top).await?,
        top_genres: tops
            .genres
            .iter()
            .take(top)
            .map(|g| ListenedGenre {
                tag_id: g.key,
                listens: g.listens,
                listened_ms: g.listened_ms,
            })
            .collect(),
        days,
    })
}

/// The first `top` of `counts` whose works the caller can still see.
async fn visible(
    storage: &Arc<dyn Storage>,
    user: RequestUser,
    counts: &[noflex_storage::music::ListenCount<WorkId>],
    top: usize,
) -> async_graphql::Result<Vec<ListenedWork>> {
    let ids: Vec<WorkId> = counts.iter().map(|c| c.key).collect();
    let seen: std::collections::HashSet<WorkId> = storage
        .accessible_work_ids(user.user_id, &ids)
        .await
        .map_err(gql_err)?
        .into_iter()
        .collect();
    let mut works: HashMap<WorkId, Work> = storage
        .get_works(&ids)
        .await
        .map_err(gql_err)?
        .into_iter()
        .filter(|w| seen.contains(&w.id))
        .map(|w| (w.id, w))
        .collect();
    Ok(counts
        .iter()
        .filter_map(|c| {
            works.remove(&c.key).map(|work| ListenedWork {
                work,
                listens: c.listens,
                listened_ms: c.listened_ms,
            })
        })
        .take(top)
        .collect())
}

fn storage<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}
