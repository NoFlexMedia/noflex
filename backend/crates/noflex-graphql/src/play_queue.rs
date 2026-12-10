// SPDX-License-Identifier: AGPL-3.0-only
//
// Play queues: what a music player works through, kept on the server so
// another of the listener's devices can pick it up or steer it. Every change
// answers the queue as it now is and tells the queue's subscribers.

use std::{collections::HashSet, pin::Pin, sync::Arc};

use async_graphql::{ComplexObject, Context, ErrorExtensions, Object, OneofObject, SimpleObject};
use futures::Stream;
use noflex_core::{PlayQueueId, PlayTarget, PlaylistId, UserId, WorkId, WorkKind};
use noflex_storage::{
    RequestUser, Storage,
    domain::Work,
    play_queue::{
        MAX_QUEUE_ITEMS, PlayQueue as StoredQueue, QueueItems, QueueOrigin, QueuePlacement,
        RepeatMode,
    },
    query::{ListWorksQuery, SortOrder},
};
use time::OffsetDateTime;
use tokio::sync::broadcast::{self, error::RecvError};

use crate::{
    access,
    error::internal,
    radio::{self, Dice, RadioInput, Station},
};

/// How many times a change without a version is retried when another
/// device's change lands in between.
const RETRIES: usize = 3;

/// Tells subscribers which queue changed.
pub struct PlayQueueHub {
    changes: broadcast::Sender<PlayQueueId>,
}

impl Default for PlayQueueHub {
    fn default() -> Self {
        Self {
            changes: broadcast::channel(256).0,
        }
    }
}

impl PlayQueueHub {
    pub(crate) fn changed(&self, id: PlayQueueId) {
        // Nobody listening is fine.
        let _ = self.changes.send(id);
    }
}

/// What a queue is made from, or what's added to one.
#[derive(Debug, Clone, OneofObject)]
pub enum PlayQueueSourceInput {
    /// An album's tracks, disc by disc.
    Album(WorkId),
    /// An artist's albums' tracks, oldest album first, then the tracks
    /// they're credited on elsewhere.
    Artist(WorkId),
    /// A playlist's tracks; an album or artist in it stands for its tracks.
    Playlist(PlaylistId),
    /// These works in order; an album or artist stands for its tracks.
    Works(Vec<WorkId>),
    /// A station that never ends: the server adds more as it plays.
    Radio(RadioInput),
    /// A journey from one track to another through the music between them.
    Adventure(crate::sonic::AdventureInput),
    /// Tracks for a description, like "late-night 90s trip hop".
    Sage(String),
}

/// One track in a queue.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlayQueueEntry {
    /// Stable within the queue: what to name it by in a change.
    pub item_id: u32,
    /// Its place in the order the queue plays.
    pub index: u32,
    pub origin: QueueOrigin,
    #[graphql(skip)]
    pub track_id: WorkId,
}

#[ComplexObject]
impl PlayQueueEntry {
    /// The track; null once the caller can't see it.
    #[graphql(complexity = 3)]
    async fn track(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Work>> {
        let user = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        match storage.get_work(self.track_id).await.map_err(internal)? {
            Some(work) => access::visible_work(storage, user, work).await,
            None => Ok(None),
        }
    }
}

/// A listener's queue.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct PlayQueue {
    pub id: PlayQueueId,
    /// What a player shows as "playing from".
    pub title: String,
    /// What the queue was made from, as it was asked for.
    pub source: async_graphql::Json<serde_json::Value>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// Once it runs out, the server keeps it going with similar tracks.
    pub autoplay: bool,
    /// A station: the server adds tracks as it plays, so it never ends.
    pub radio: bool,
    /// The guest DJ slipping picks in between tracks, if any.
    pub dj: Option<noflex_storage::play_queue::GuestDj>,
    /// The item playing or about to; null for an empty queue.
    pub current_item_id: Option<u32>,
    /// How far into the current item the listener is.
    pub position_ms: i64,
    /// Goes up with every change: send it with a change to have it refused
    /// if someone else's landed first.
    pub version: i64,
    pub length: u32,
    pub updated_at: OffsetDateTime,
}

impl From<StoredQueue> for PlayQueue {
    fn from(q: StoredQueue) -> Self {
        let radio = Station::from_source(&q.source).is_some();
        Self {
            id: q.id,
            title: q.title,
            source: async_graphql::Json(q.source),
            shuffle: q.shuffle,
            repeat: q.repeat,
            autoplay: q.autoplay,
            radio,
            dj: q.dj,
            current_item_id: q.current,
            position_ms: q.position_ms,
            version: q.version,
            length: q.length,
            updated_at: q.updated_at,
        }
    }
}

#[ComplexObject]
impl PlayQueue {
    /// Up to `first` (default 100, at most 500) items in play order from
    /// `offset`; leave `offset` out for a window starting a few tracks
    /// before the current one.
    #[graphql(complexity = "first.unwrap_or(100).clamp(1, 500) as usize * child_complexity")]
    async fn items(
        &self,
        ctx: &Context<'_>,
        offset: Option<u32>,
        first: Option<u32>,
    ) -> async_graphql::Result<Vec<PlayQueueEntry>> {
        let storage = storage(ctx)?;
        let limit = first.unwrap_or(100).clamp(1, 500);
        let offset = match offset {
            Some(offset) => offset,
            None => self
                .current_index(ctx)
                .await?
                .unwrap_or(0)
                .saturating_sub(5),
        };
        let items = storage
            .play_queue_items(self.id, offset, limit)
            .await
            .map_err(internal)?;
        Ok(items
            .into_iter()
            .enumerate()
            .map(|(i, item)| PlayQueueEntry {
                item_id: item.id,
                index: offset + i as u32,
                origin: item.origin,
                track_id: item.track,
            })
            .collect())
    }

    /// The current item's place in play order.
    async fn current_index(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<u32>> {
        let Some(current) = self.current_item_id else {
            return Ok(None);
        };
        let items = storage(ctx)?
            .play_queue_items(self.id, 0, MAX_QUEUE_ITEMS as u32)
            .await
            .map_err(internal)?;
        Ok(items
            .iter()
            .position(|item| item.id == current)
            .map(|i| i as u32))
    }
}

fn storage<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

fn hub<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<PlayQueueHub>> {
    ctx.data::<Arc<PlayQueueHub>>()
        .map_err(|_| async_graphql::Error::new("play queues not configured"))
}

fn not_found() -> async_graphql::Error {
    async_graphql::Error::new("play queue not found").extend_with(|_, e| e.set("code", "NOT_FOUND"))
}

fn conflict() -> async_graphql::Error {
    async_graphql::Error::new("the queue changed; read it again")
        .extend_with(|_, e| e.set("code", "CONFLICT"))
}

/// A fresh shuffle seed: the random bits of a v7 UUID.
pub(crate) fn seed() -> u64 {
    uuid::Uuid::now_v7().as_u128() as u64
}

/// Every track of `parent` the caller can see, in place order.
async fn tracks_under(
    storage: &dyn Storage,
    user: RequestUser,
    parent: WorkId,
    kind: WorkKind,
    sort: SortOrder,
) -> async_graphql::Result<Vec<Work>> {
    let mut out = Vec::new();
    let mut cursor = None;
    loop {
        let page = storage
            .list_works(&ListWorksQuery {
                access_user_id: Some(user.user_id),
                parent: Some(parent),
                kinds: vec![kind],
                sort,
                limit: 500,
                cursor,
                ..Default::default()
            })
            .await
            .map_err(internal)?;
        out.extend(page.items.iter().cloned());
        cursor = page.next_cursor();
        if cursor.is_none() || out.len() >= MAX_QUEUE_ITEMS {
            return Ok(out);
        }
    }
}

/// The tracks `work` stands for: itself, an album's, or an artist's.
async fn expand(
    storage: &dyn Storage,
    user: RequestUser,
    work: &Work,
) -> async_graphql::Result<Vec<WorkId>> {
    Ok(match work.kind {
        WorkKind::Track => vec![work.id],
        WorkKind::Album => {
            tracks_under(storage, user, work.id, WorkKind::Track, SortOrder::IndexAsc)
                .await?
                .iter()
                .map(|t| t.id)
                .collect()
        }
        WorkKind::Artist => {
            let mut albums =
                tracks_under(storage, user, work.id, WorkKind::Album, SortOrder::YearAsc).await?;
            albums.sort_by_key(|a| (a.year.is_none(), a.year));
            let mut tracks = Vec::new();
            for album in &albums {
                for track in tracks_under(
                    storage,
                    user,
                    album.id,
                    WorkKind::Track,
                    SortOrder::IndexAsc,
                )
                .await?
                {
                    tracks.push(track.id);
                }
                if tracks.len() >= MAX_QUEUE_ITEMS {
                    return Ok(tracks);
                }
            }
            let own: std::collections::HashSet<WorkId> = tracks.iter().copied().collect();
            for track in storage
                .artist_top_tracks(work.id, user.user_id, MAX_QUEUE_ITEMS as u32)
                .await
                .map_err(internal)?
            {
                if !own.contains(&track.id) {
                    tracks.push(track.id);
                }
            }
            tracks
        }
        _ => Vec::new(),
    })
}

/// The tracks `source` stands for, as the caller may play them, and a title
/// to show for it.
async fn resolve(
    storage: &dyn Storage,
    registry: Option<&Arc<noflex_plugin_host::PluginRegistry>>,
    user: RequestUser,
    source: &PlayQueueSourceInput,
) -> async_graphql::Result<(Vec<WorkId>, String)> {
    let works = match source {
        PlayQueueSourceInput::Adventure(input) => {
            let path = crate::sonic::adventure(storage, user, input).await?;
            let names = storage
                .get_works(&[input.from, input.to])
                .await
                .map_err(internal)?
                .into_iter()
                .map(|w| w.title)
                .collect::<Vec<_>>();
            return Ok((path, names.join(" to ")));
        }
        PlayQueueSourceInput::Sage(prompt) => {
            let prompt = prompt.trim();
            if prompt.is_empty() || prompt.chars().count() > 300 {
                return Err(async_graphql::Error::new(
                    "a description is 1 to 300 characters",
                ));
            }
            return crate::sonic::sage(storage, registry, user, prompt).await;
        }
        PlayQueueSourceInput::Radio(input) => {
            let mut station = Station {
                radio: input.clone(),
                progress: Default::default(),
            };
            // A track's radio starts with the track itself.
            let lead: Vec<WorkId> = match (input.kind, input.seed) {
                (radio::RadioKind::Track, Some(seed)) => storage
                    .accessible_work_ids(user.user_id, &[seed])
                    .await
                    .map_err(internal)?,
                _ => Vec::new(),
            };
            let exclude: HashSet<WorkId> = lead.iter().copied().collect();
            let mut tracks = lead;
            tracks.extend(
                radio::next(
                    storage,
                    user,
                    &mut station,
                    radio::BATCH,
                    &exclude,
                    &[],
                    &mut Dice::new(seed()),
                )
                .await?,
            );
            return Ok((tracks, radio::title(storage, input).await?));
        }
        PlayQueueSourceInput::Album(id) | PlayQueueSourceInput::Artist(id) => vec![*id],
        PlayQueueSourceInput::Works(ids) => ids.clone(),
        PlayQueueSourceInput::Playlist(id) => {
            let playlist = storage
                .get_playlist(*id)
                .await
                .map_err(internal)?
                .filter(|p| p.owner_id == user.user_id || user.is_admin)
                .ok_or_else(|| async_graphql::Error::new("playlist not found"))?;
            if let Some(smart) = &playlist.smart {
                let mut tracks = Vec::new();
                let mut cursor = None;
                loop {
                    let page = playlist
                        .smart_tracks(storage, user, smart, 500, cursor)
                        .await?;
                    tracks.extend(page.items.iter().map(|w| w.id));
                    cursor = page.next_cursor();
                    if cursor.is_none() || tracks.len() >= MAX_QUEUE_ITEMS {
                        break;
                    }
                }
                tracks.truncate(MAX_QUEUE_ITEMS);
                return Ok((tracks, playlist.title));
            }
            let mut works = Vec::new();
            let mut cursor = None;
            loop {
                let page = storage
                    .playlist_items(*id, user, 500, cursor)
                    .await
                    .map_err(internal)?;
                works.extend(page.items.iter().filter_map(|t| match t {
                    PlayTarget::Work(w) => Some(*w),
                    PlayTarget::Edition(_) => None,
                }));
                cursor = page.next_cursor();
                if cursor.is_none() || works.len() >= MAX_QUEUE_ITEMS {
                    break;
                }
            }
            let tracks = expand_all(storage, user, &works).await?;
            return Ok((tracks, playlist.title));
        }
    };
    let tracks = expand_all(storage, user, &works).await?;
    let title = match source {
        PlayQueueSourceInput::Works(ids) if ids.len() != 1 => String::new(),
        _ => match works.first() {
            Some(first) => storage
                .get_work(*first)
                .await
                .map_err(internal)?
                .map(|w| w.title)
                .unwrap_or_default(),
            None => String::new(),
        },
    };
    Ok((tracks, title))
}

async fn expand_all(
    storage: &dyn Storage,
    user: RequestUser,
    works: &[WorkId],
) -> async_graphql::Result<Vec<WorkId>> {
    let visible = storage
        .accessible_work_ids(user.user_id, works)
        .await
        .map_err(internal)?;
    let mut tracks = Vec::new();
    for work in storage.get_works(&visible).await.map_err(internal)? {
        tracks.extend(expand(storage, user, &work).await?);
        if tracks.len() >= MAX_QUEUE_ITEMS {
            break;
        }
    }
    tracks.truncate(MAX_QUEUE_ITEMS);
    Ok(tracks)
}

/// The tracks a listener named themselves in `source`, which play even
/// when hidden: a track played, queued or radio'd on its own, and a
/// journey's two ends.
fn picked_directly(source: &PlayQueueSourceInput) -> HashSet<WorkId> {
    match source {
        PlayQueueSourceInput::Works(ids) if ids.len() == 1 => ids.iter().copied().collect(),
        PlayQueueSourceInput::Adventure(input) => [input.from, input.to].into(),
        PlayQueueSourceInput::Radio(input) if input.kind == radio::RadioKind::Track => {
            input.seed.into_iter().collect()
        }
        _ => HashSet::new(),
    }
}

/// `tracks` without those the listener hid ("Don't play this"), but for
/// `keep` (what they picked themselves).
async fn without_hidden(
    storage: &dyn Storage,
    user: RequestUser,
    tracks: Vec<WorkId>,
    keep: &HashSet<WorkId>,
) -> async_graphql::Result<Vec<WorkId>> {
    let hidden = radio::hidden_among(storage, user, &tracks).await?;
    if hidden.is_empty() {
        return Ok(tracks);
    }
    Ok(tracks
        .into_iter()
        .filter(|t| !hidden.contains(t) || keep.contains(t))
        .collect())
}

/// Apply `change` to `owner`'s queue `id` and store it. With `version`, a
/// queue changed since is refused; without, the change is made to whatever
/// is current, retried if another lands in between.
async fn change<F>(
    ctx: &Context<'_>,
    id: PlayQueueId,
    owner: UserId,
    version: Option<i64>,
    mut change: F,
) -> async_graphql::Result<PlayQueue>
where
    F: FnMut(&mut StoredQueue, &mut QueueItems) -> async_graphql::Result<()>,
{
    let storage = storage(ctx)?;
    for _ in 0..RETRIES {
        let mut queue = storage
            .play_queue(id, owner)
            .await
            .map_err(internal)?
            .ok_or_else(not_found)?;
        if version.is_some_and(|v| v != queue.version) {
            return Err(conflict());
        }
        let items = storage
            .play_queue_items(id, 0, MAX_QUEUE_ITEMS as u32)
            .await
            .map_err(internal)?;
        let mut items = QueueItems {
            items,
            current: queue.current,
            next_item_id: queue.next_item_id,
        };
        change(&mut queue, &mut items)?;
        if items.current != queue.current {
            queue.position_ms = 0;
        }
        queue.current = items.current;
        if let Some(saved) = storage
            .save_play_queue(&queue, Some(&items), Some(queue.version))
            .await
            .map_err(internal)?
        {
            hub(ctx)?.changed(id);
            return Ok(saved.into());
        }
        if version.is_some() {
            return Err(conflict());
        }
    }
    Err(conflict())
}

#[derive(Default)]
pub(crate) struct PlayQueueQuery;

#[Object]
impl PlayQueueQuery {
    /// One of the caller's queues; null when it isn't theirs or is gone.
    async fn play_queue(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
    ) -> async_graphql::Result<Option<PlayQueue>> {
        let user = access::request_user(ctx)?;
        Ok(storage(ctx)?
            .play_queue(id, user.user_id)
            .await
            .map_err(internal)?
            .map(PlayQueue::from))
    }

    /// The caller's queues, most recently played first, for picking up
    /// where they left off. `first` defaults to 10, at most 20.
    async fn my_play_queues(
        &self,
        ctx: &Context<'_>,
        first: Option<u32>,
    ) -> async_graphql::Result<Vec<PlayQueue>> {
        let user = access::request_user(ctx)?;
        Ok(storage(ctx)?
            .list_play_queues(user.user_id, first.unwrap_or(10).clamp(1, 20))
            .await
            .map_err(internal)?
            .into_iter()
            .map(PlayQueue::from)
            .collect())
    }
}

#[derive(Default)]
pub(crate) struct PlayQueueMutation;

#[Object]
impl PlayQueueMutation {
    /// A new queue of `source`'s tracks the caller can see, starting at
    /// `startWorkId` when it's among them (else at `startIndex`, else the
    /// first). Shuffled, that track plays first and the rest at random.
    /// Tracks the caller hid are left out, but for the one it starts at and
    /// a track named on its own.
    #[allow(clippy::too_many_arguments)]
    async fn create_play_queue(
        &self,
        ctx: &Context<'_>,
        source: PlayQueueSourceInput,
        start_work_id: Option<WorkId>,
        start_index: Option<u32>,
        #[graphql(default)] shuffle: bool,
        #[graphql(default)] repeat: RepeatMode,
        #[graphql(default)] autoplay: bool,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        let registry = ctx.data_opt::<Arc<noflex_plugin_host::PluginRegistry>>();
        let (tracks, title) = resolve(storage.as_ref(), registry, user, &source).await?;
        let chosen = start_work_id
            .filter(|w| tracks.contains(w))
            .or_else(|| start_index.and_then(|i| tracks.get(i as usize).copied()));
        // A hidden track plays only when it's the one the listener started
        // on, or named on its own.
        let mut keep = picked_directly(&source);
        keep.extend(chosen);
        let tracks = without_hidden(storage.as_ref(), user, tracks, &keep).await?;
        let start = chosen
            .and_then(|w| tracks.iter().position(|t| *t == w))
            .unwrap_or(0);
        // Shuffling a whole source with no chosen track starts anywhere.
        let start = if shuffle && chosen.is_none() {
            (seed() as usize) % tracks.len().max(1)
        } else {
            start
        };
        let items = QueueItems::build(&tracks, start, shuffle, seed());
        let now = OffsetDateTime::now_utc();
        let queue = StoredQueue {
            id: PlayQueueId::new(),
            owner: user.user_id,
            source: serde_json::to_value(source_json(&source)).map_err(internal)?,
            title,
            shuffle,
            repeat,
            autoplay,
            dj: None,
            current: items.current,
            position_ms: 0,
            version: 0,
            next_item_id: items.next_item_id,
            length: 0,
            created_at: now,
            updated_at: now,
        };
        let saved = storage
            .save_play_queue(&queue, Some(&items), None)
            .await
            .map_err(internal)?
            .ok_or_else(|| internal("new play queue not stored"))?;
        Ok(saved.into())
    }

    /// Add `source`'s tracks to the queue, next or at the end. Tracks past
    /// the queue's size limit are left out.
    async fn play_queue_add(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        source: PlayQueueSourceInput,
        #[graphql(default_with = "QueuePlacement::Last")] placement: QueuePlacement,
        version: Option<i64>,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        let registry = ctx.data_opt::<Arc<noflex_plugin_host::PluginRegistry>>();
        let storage = storage(ctx)?.as_ref();
        let (tracks, _) = resolve(storage, registry, user, &source).await?;
        let tracks = without_hidden(storage, user, tracks, &picked_directly(&source)).await?;
        change(ctx, id, user.user_id, version, |_, items| {
            items.add(&tracks, placement, QueueOrigin::Added);
            Ok(())
        })
        .await
    }

    /// Take the items named out of the queue.
    async fn play_queue_remove(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        item_ids: Vec<u32>,
        version: Option<i64>,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        change(ctx, id, user.user_id, version, |_, items| {
            items.remove(&item_ids);
            Ok(())
        })
        .await
    }

    /// Move an item to just after `afterItemId`, or to the front without it.
    async fn play_queue_move(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        item_id: u32,
        after_item_id: Option<u32>,
        version: Option<i64>,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        change(ctx, id, user.user_id, version, |queue, items| {
            if items.move_item(item_id, after_item_id, queue.shuffle) {
                Ok(())
            } else {
                Err(async_graphql::Error::new("no such item in the queue"))
            }
        })
        .await
    }

    /// Everything after the current track goes.
    async fn play_queue_clear_upcoming(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        version: Option<i64>,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        change(ctx, id, user.user_id, version, |_, items| {
            items.clear_upcoming();
            Ok(())
        })
        .await
    }

    /// Shuffle what's after the current track, or put the queue back in its
    /// own order from the current track on.
    async fn play_queue_set_shuffle(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        shuffle: bool,
        version: Option<i64>,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        let seed = seed();
        change(ctx, id, user.user_id, version, |queue, items| {
            if queue.shuffle != shuffle {
                items.set_shuffle(shuffle, seed);
                queue.shuffle = shuffle;
            }
            Ok(())
        })
        .await
    }

    /// How the queue repeats at its end.
    async fn play_queue_set_repeat(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        repeat: RepeatMode,
        version: Option<i64>,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        change(ctx, id, user.user_id, version, |queue, _| {
            queue.repeat = repeat;
            Ok(())
        })
        .await
    }

    /// Where the player is: which item, and how far into it. A player
    /// reports this as it plays and whenever it skips; another device reads
    /// it to pick the queue up. Moving within an item doesn't change the
    /// queue's version.
    async fn play_queue_position(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        item_id: u32,
        position_ms: i64,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        let before = storage
            .play_queue(id, user.user_id)
            .await
            .map_err(internal)?
            .ok_or_else(not_found)?;
        let queue = storage
            .set_play_queue_position(id, user.user_id, item_id, position_ms)
            .await
            .map_err(internal)?
            .ok_or_else(|| async_graphql::Error::new("no such item in the queue"))?;
        if queue.version != before.version {
            hub(ctx)?.changed(id);
        }
        // A guest DJ slips a pick in after the track now playing; the report
        // stands either way.
        let queue = match guest_dj(ctx, user, &queue).await {
            Ok(Some(changed)) => changed,
            Ok(None) => queue,
            Err(e) => {
                tracing::warn!(queue = %id, error = ?e.message, "guest DJ pick failed");
                queue
            }
        };
        // A station or an autoplaying queue near its end gets more.
        match refill(ctx, user, &queue).await {
            Ok(Some(refilled)) => Ok(refilled),
            Ok(None) => Ok(queue.into()),
            Err(e) => {
                tracing::warn!(queue = %id, error = ?e.message, "play queue refill failed");
                Ok(queue.into())
            }
        }
    }

    /// Have a guest DJ slip their own picks in between tracks, or stop them
    /// with null.
    async fn play_queue_set_dj(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        dj: Option<noflex_storage::play_queue::GuestDj>,
        version: Option<i64>,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        change(ctx, id, user.user_id, version, |queue, _| {
            queue.dj = dj;
            Ok(())
        })
        .await
    }

    /// Keep the queue going past its end with similar tracks.
    async fn play_queue_set_autoplay(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        autoplay: bool,
        version: Option<i64>,
    ) -> async_graphql::Result<PlayQueue> {
        let user = access::request_user(ctx)?;
        change(ctx, id, user.user_id, version, |queue, _| {
            queue.autoplay = autoplay;
            Ok(())
        })
        .await
    }

    /// A new playlist of the caller's queue `id`, named `title`: its tracks
    /// in the order they play, each once (where it first comes), leaving out
    /// any the caller can no longer see. A radio's is what it has queued so
    /// far.
    async fn save_play_queue_as_playlist(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
        title: String,
    ) -> async_graphql::Result<noflex_storage::domain::Playlist> {
        let user = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        if title.trim().is_empty() {
            return Err(async_graphql::Error::new("title is required"));
        }
        if storage
            .play_queue(id, user.user_id)
            .await
            .map_err(internal)?
            .is_none()
        {
            return Err(async_graphql::Error::new("play queue not found"));
        }
        let items = storage
            .play_queue_items(id, 0, MAX_QUEUE_ITEMS as u32)
            .await
            .map_err(internal)?;
        let tracks: Vec<WorkId> = items.iter().map(|item| item.track).collect();
        let visible: HashSet<WorkId> = storage
            .accessible_work_ids(user.user_id, &tracks)
            .await
            .map_err(internal)?
            .into_iter()
            .collect();
        let targets: Vec<PlayTarget> = tracks
            .into_iter()
            .filter(|track| visible.contains(track))
            .map(PlayTarget::Work)
            .collect();
        let now = OffsetDateTime::now_utc();
        let playlist = noflex_storage::domain::Playlist {
            id: PlaylistId::new(),
            owner_id: user.user_id,
            title,
            overview: None,
            created_at: now,
            updated_at: now,
            smart: None,
        };
        storage.create_playlist(&playlist).await.map_err(internal)?;
        if let Err(e) = storage.set_playlist_items(playlist.id, &targets).await {
            // Half a playlist is worse than none.
            let _ = storage.delete_playlist(playlist.id).await;
            return Err(internal(e));
        }
        Ok(playlist)
    }

    /// Delete one of the caller's queues, returning it; null when there was
    /// none.
    async fn delete_play_queue(
        &self,
        ctx: &Context<'_>,
        id: PlayQueueId,
    ) -> async_graphql::Result<Option<PlayQueue>> {
        let user = access::request_user(ctx)?;
        let deleted = storage(ctx)?
            .delete_play_queue(id, user.user_id)
            .await
            .map_err(internal)?;
        if deleted.is_some() {
            hub(ctx)?.changed(id);
        }
        Ok(deleted.map(PlayQueue::from))
    }
}

/// What a source is stored as: the shape the client sent.
fn source_json(source: &PlayQueueSourceInput) -> serde_json::Value {
    match source {
        PlayQueueSourceInput::Album(id) => serde_json::json!({ "album": id.to_string() }),
        PlayQueueSourceInput::Artist(id) => serde_json::json!({ "artist": id.to_string() }),
        PlayQueueSourceInput::Playlist(id) => serde_json::json!({ "playlist": id.to_string() }),
        PlayQueueSourceInput::Works(ids) => serde_json::json!({
            "works": ids.iter().map(ToString::to_string).collect::<Vec<_>>()
        }),
        PlayQueueSourceInput::Adventure(input) => serde_json::json!({
            "adventure": { "from": input.from.to_string(), "to": input.to.to_string() }
        }),
        PlayQueueSourceInput::Sage(prompt) => serde_json::json!({ "sage": prompt }),
        PlayQueueSourceInput::Radio(input) => Station {
            radio: input.clone(),
            progress: Default::default(),
        }
        .to_source(),
    }
}

/// The queue now, and again after every change; ends when it's deleted.
pub(crate) async fn watch(
    ctx: &Context<'_>,
    id: PlayQueueId,
) -> async_graphql::Result<Pin<Box<dyn Stream<Item = PlayQueue> + Send + 'static>>> {
    let user = access::request_user(ctx)?;
    let storage = storage(ctx)?.clone();
    let mut changes = hub(ctx)?.changes.subscribe();
    let first = storage
        .play_queue(id, user.user_id)
        .await
        .map_err(internal)?
        .ok_or_else(not_found)?;
    Ok(Box::pin(async_stream::stream! {
        let mut version = first.version;
        yield PlayQueue::from(first);
        loop {
            match changes.recv().await {
                Ok(changed) if changed != id => continue,
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
            match storage.play_queue(id, user.user_id).await {
                Ok(Some(now)) if now.version != version => {
                    version = now.version;
                    yield PlayQueue::from(now);
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(e) => tracing::warn!(queue = %id, error = %e, "reading play queue failed"),
            }
        }
    }))
}

/// Add the next tracks to a station, or to an autoplaying queue, once the
/// player is within [`radio::REFILL_WITHIN`] of its end. `None` when it
/// doesn't need any, or nothing more was found.
async fn refill(
    ctx: &Context<'_>,
    user: RequestUser,
    queue: &StoredQueue,
) -> async_graphql::Result<Option<PlayQueue>> {
    let station = Station::from_source(&queue.source);
    if station.is_none() && !queue.autoplay {
        return Ok(None);
    }
    let storage = storage(ctx)?;
    let items = storage
        .play_queue_items(queue.id, 0, MAX_QUEUE_ITEMS as u32)
        .await
        .map_err(internal)?;
    let at = queue
        .current
        .and_then(|c| items.iter().position(|i| i.id == c))
        .unwrap_or(0);
    if items.len().saturating_sub(at + 1) >= radio::REFILL_WITHIN {
        return Ok(None);
    }
    let exclude: HashSet<WorkId> = items.iter().map(|i| i.track).collect();
    let last: Vec<WorkId> = items.iter().rev().take(3).map(|i| i.track).collect();
    let credits = storage.track_artists(&last).await.map_err(internal)?;
    let recent: Vec<WorkId> = last
        .iter()
        .rev()
        .filter_map(|t| credits.get(t).and_then(|c| c.first()).map(|c| c.artist))
        .collect();
    let mut dice = Dice::new(seed());
    let (tracks, origin, source) = match station {
        Some(mut station) => {
            let tracks = radio::next(
                storage.as_ref(),
                user,
                &mut station,
                radio::BATCH,
                &exclude,
                &recent,
                &mut dice,
            )
            .await?;
            (tracks, QueueOrigin::Source, Some(station.to_source()))
        }
        None => {
            let candidates = radio::similar_tracks(storage.as_ref(), user, &last).await?;
            let tracks = radio::pick(candidates, radio::BATCH, &exclude, &recent, &mut dice);
            (tracks, QueueOrigin::Autoplay, None)
        }
    };
    if tracks.is_empty() {
        return Ok(None);
    }
    let changed = change(ctx, queue.id, user.user_id, None, |queue, items| {
        let fresh: Vec<WorkId> = tracks
            .iter()
            .copied()
            .filter(|t| !items.items.iter().any(|i| i.track == *t))
            .collect();
        items.add(&fresh, QueuePlacement::Last, origin);
        if let Some(source) = &source {
            queue.source = source.clone();
        }
        Ok(())
    })
    .await?;
    Ok(Some(changed))
}

/// How many tracks play between a guest DJ's picks.
const DJ_EVERY: usize = 3;

/// Slip the guest DJ's pick in after the current track, when the last
/// [`DJ_EVERY`] tracks up to it held none of theirs and the next isn't
/// one. Returns the stored queue after, or `None` when nothing changed.
async fn guest_dj(
    ctx: &Context<'_>,
    user: RequestUser,
    queue: &StoredQueue,
) -> async_graphql::Result<Option<StoredQueue>> {
    let Some(dj) = queue.dj else {
        return Ok(None);
    };
    let storage = storage(ctx)?;
    let items = storage
        .play_queue_items(queue.id, 0, MAX_QUEUE_ITEMS as u32)
        .await
        .map_err(internal)?;
    let Some(at) = queue
        .current
        .and_then(|c| items.iter().position(|i| i.id == c))
    else {
        return Ok(None);
    };
    let lately = &items[at.saturating_sub(DJ_EVERY - 1)..=at];
    let next_is_dj = items
        .get(at + 1)
        .is_some_and(|i| i.origin == QueueOrigin::Dj);
    if next_is_dj || lately.iter().any(|i| i.origin == QueueOrigin::Dj) {
        return Ok(None);
    }
    let Some(playing) = storage.get_work(items[at].track).await.map_err(internal)? else {
        return Ok(None);
    };
    let exclude: HashSet<WorkId> = items.iter().map(|i| i.track).collect();
    let Some(pick) = radio::dj_pick(
        storage.as_ref(),
        user,
        dj,
        &playing,
        &exclude,
        &mut Dice::new(seed()),
    )
    .await?
    else {
        return Ok(None);
    };
    change(ctx, queue.id, user.user_id, None, |_, items| {
        items.add(&[pick], QueuePlacement::Next, QueueOrigin::Dj);
        Ok(())
    })
    .await?;
    storage
        .play_queue(queue.id, user.user_id)
        .await
        .map_err(internal)
}
