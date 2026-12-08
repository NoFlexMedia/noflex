// SPDX-License-Identifier: AGPL-3.0-only
//
// What a user is likely to watch next, in priority order. Smart transcoding
// prepares these titles and smart downloads carry them, so both agree on what
// matters most.

use std::collections::{HashMap, HashSet};

use noflex_core::{PlayTarget, UserId, WorkId, WorkKind};
use noflex_storage::{
    RequestUser, Storage,
    domain::{Device, DeviceSeriesSubscription, MediaFile, Work},
    error::StorageResult,
};
use noflex_transcoder::probe::ProbeReport;
use serde::Deserialize;
use time::{Duration, OffsetDateTime};

use crate::recommend;

/// How long a "Continue Watching" entry survives without activity.
pub(crate) const CONTINUE_WATCHING_DECAY: Duration = Duration::days(90);

/// How many continue-watching entries are worth considering.
const CONTINUE_LIMIT: u32 = 50;

const FULFILLED_REQUEST_WINDOW: Duration = Duration::days(14);
const FULFILLED_REQUEST_LIMIT: u32 = 8;

/// How far ahead of the user to look.
#[derive(Debug, Clone, Copy)]
pub struct LikelyOptions {
    /// Episodes to include after each next episode.
    pub lookahead_episodes: u32,
    /// Top recommendations to include.
    pub recommendations: u32,
}

/// Playable works `user` can access that they're likely to watch next, most
/// likely first: continue-watching entries, each followed by the episodes after
/// it, then top recommendations. A recommended series stands for its first
/// episode. Works appear once, at their earliest position. Inaccessible
/// episodes are omitted without extending the lookahead or recommendation list.
pub async fn likely_watched(
    storage: &dyn Storage,
    embedder_namespace: Option<&str>,
    user: RequestUser,
    options: LikelyOptions,
    now: OffsetDateTime,
) -> StorageResult<Vec<Work>> {
    watch_predictions(storage, embedder_namespace, user, options, now, false)
        .await
        .map(|(likely, _)| likely)
}

/// One recently fulfilled movie to give a turn on download-enabled devices.
pub struct RequestAssist {
    /// Insert before this index in the ordinary predictions.
    pub position: usize,
    /// The accessible local movie, not necessarily ready for this device yet.
    pub work: Work,
}

/// Ordinary predictions and, if `request_assist` is enabled, one optional
/// movie to rank after active viewing and the first ordinary recommendation.
/// Only enable the assist for devices with predictive downloads allowed.
pub async fn watch_predictions(
    storage: &dyn Storage,
    embedder_namespace: Option<&str>,
    user: RequestUser,
    options: LikelyOptions,
    now: OffsetDateTime,
    request_assist: bool,
) -> StorageResult<(Vec<Work>, Option<RequestAssist>)> {
    let continuing = storage
        .continue_watching(user.user_id, now - CONTINUE_WATCHING_DECAY, CONTINUE_LIMIT)
        .await?;
    let accessible = accessible_ids(storage, user.user_id, &continuing).await?;

    let mut seen: HashSet<WorkId> = HashSet::new();
    let mut likely = Vec::new();
    for work in continuing {
        if !accessible.contains(&work.id) {
            continue;
        }
        let following = following_episodes(storage, &work, options.lookahead_episodes).await?;
        for candidate in std::iter::once(work).chain(following) {
            if seen.insert(candidate.id) {
                likely.push(candidate);
            }
        }
    }

    let continue_count = likely.len();
    if options.recommendations > 0 {
        let recommended = recommend::recommendations(
            storage,
            embedder_namespace,
            user,
            None,
            options.recommendations,
            now,
        )
        .await?;
        for work in recommended {
            let playable = if work.kind == WorkKind::Series {
                storage.episodes_after(work.id, 0, 0, 1).await?.pop()
            } else {
                Some(work)
            };
            if let Some(playable) = playable
                && seen.insert(playable.id)
            {
                likely.push(playable);
            }
        }
    }
    // An episode can carry a stricter rating than the series it came from.
    let accessible = accessible_ids(storage, user.user_id, &likely).await?;
    let continuing = likely[..continue_count]
        .iter()
        .filter(|work| accessible.contains(&work.id))
        .count();
    likely.retain(|work| accessible.contains(&work.id));

    let mut assist = None;
    if request_assist {
        let position = (continuing + 1).min(likely.len());
        match fulfilled_movie(storage, user.user_id, now, &likely[..position]).await {
            Ok(work) => assist = work.map(|work| RequestAssist { position, work }),
            Err(error) => {
                tracing::warn!(user = %user.user_id, %error, "smart downloads: request assist unavailable")
            }
        }
    }
    Ok((likely, assist))
}

async fn fulfilled_movie(
    storage: &dyn Storage,
    user: UserId,
    now: OffsetDateTime,
    ahead: &[Work],
) -> StorageResult<Option<Work>> {
    let mut ids = storage
        .recently_fulfilled_movie_requests(
            user,
            now - FULFILLED_REQUEST_WINDOW,
            now,
            FULFILLED_REQUEST_LIMIT,
        )
        .await?;
    let mut seen: HashSet<_> = ahead.iter().map(|work| work.id).collect();
    ids.retain(|id| seen.insert(*id));
    if ids.is_empty() {
        return Ok(None);
    }
    let visible = storage.accessible_work_ids(user, &ids).await?;
    for work in storage.get_works(&visible).await? {
        if work.kind == WorkKind::Movie
            && work.parent_id.is_none()
            && !storage
                .user_data(user, PlayTarget::Work(work.id))
                .await?
                .played
            && !playable_sources(storage, &work).await?.is_empty()
        {
            return Ok(Some(work));
        }
    }
    Ok(None)
}

async fn accessible_ids(
    storage: &dyn Storage,
    user: UserId,
    works: &[Work],
) -> StorageResult<HashSet<WorkId>> {
    let ids = works.iter().map(|work| work.id).collect::<Vec<_>>();
    Ok(storage
        .accessible_work_ids(user, &ids)
        .await?
        .into_iter()
        .collect())
}

/// Load only existing works accessible to `user`, keyed by ID for ancestry checks.
pub(crate) async fn visible_works(
    storage: &dyn Storage,
    user: UserId,
    ids: &[WorkId],
) -> StorageResult<HashMap<WorkId, Work>> {
    let visible = storage.accessible_work_ids(user, ids).await?;
    Ok(storage
        .get_works(&visible)
        .await?
        .into_iter()
        .map(|work| (work.id, work))
        .collect())
}

/// Check the subscription's regular episode hierarchy. All three works must
/// have been checked for access. Direct episodes are outside `episodes_after`'s
/// season-based traversal, so they cannot establish subscription provenance.
pub(crate) fn regular_episode_of(episode: &Work, season: &Work, series: &Work) -> bool {
    series.kind == WorkKind::Series
        && season.kind == WorkKind::Season
        && episode.kind == WorkKind::Episode
        && season.parent_id == Some(series.id)
        && episode.parent_id == Some(season.id)
        && season.library_id == series.library_id
        && episode.library_id == series.library_id
        && season.index_number.is_some_and(|number| number > 0)
        && episode.parent_index == season.index_number
}

/// An episode a device's series subscription wants, whether or not a compatible
/// download is ready.
#[derive(Debug)]
pub struct SubscribedEpisode {
    /// The subscription's series, not the episode's immediate season parent.
    pub series_id: WorkId,
    /// The available episode the device's owner hasn't finished.
    pub work: Work,
}

/// The next available, accessible, unwatched regular episodes of each active
/// subscription. Interleaves series by episode rank; the first episode of each
/// is ahead of all second episodes. `device` must come from the registry.
pub async fn subscribed_episodes(
    storage: &dyn Storage,
    device: &Device,
) -> StorageResult<Vec<SubscribedEpisode>> {
    let subscriptions = storage.device_series_subscriptions(device.id).await?;
    select_subscribed_episodes(storage, device, &subscriptions).await
}

/// Select using the same subscription snapshot as the caller's cleanup checks.
pub(crate) async fn select_subscribed_episodes(
    storage: &dyn Storage,
    device: &Device,
    subscriptions: &[DeviceSeriesSubscription],
) -> StorageResult<Vec<SubscribedEpisode>> {
    const PAGE: u32 = 50;
    let user = device.user_id;
    let active = subscriptions.iter().filter(|sub| !sub.paused);
    let ids = active.clone().map(|sub| sub.series_id).collect::<Vec<_>>();
    let series = visible_works(storage, user, &ids).await?;
    let mut ranked = Vec::new();
    for sub in active {
        let Some(series) = series
            .get(&sub.series_id)
            .filter(|work| work.kind == WorkKind::Series)
        else {
            continue;
        };
        let mut after = (0, 0);
        let mut rank = 0;
        while rank < sub.episode_count {
            let mut page = storage
                .episodes_after(sub.series_id, after.0, after.1, PAGE)
                .await?;
            let Some(last) = page.last() else { break };
            let next = (
                last.parent_index.unwrap_or(after.0),
                last.index_number.unwrap_or(i32::MIN),
            );
            let last_page = page.len() < PAGE as usize;
            let ids = page
                .iter()
                .flat_map(|episode| std::iter::once(episode.id).chain(episode.parent_id))
                .collect::<Vec<_>>();
            let accessible: HashSet<_> = storage
                .accessible_work_ids(user, &ids)
                .await?
                .into_iter()
                .collect();
            let parents: HashSet<_> = page
                .iter()
                .filter(|episode| accessible.contains(&episode.id))
                .filter_map(|episode| episode.parent_id)
                .filter(|parent| accessible.contains(parent))
                .collect();
            let ids = parents.into_iter().collect::<Vec<_>>();
            let parents: HashMap<_, _> = storage
                .get_works(&ids)
                .await?
                .into_iter()
                .map(|work| (work.id, work))
                .collect();
            page.retain(|episode| {
                accessible.contains(&episode.id)
                    && episode
                        .parent_id
                        .and_then(|id| parents.get(&id))
                        .is_some_and(|season| regular_episode_of(episode, season, series))
            });
            let ids = page.iter().map(|episode| episode.id).collect::<Vec<_>>();
            let state = storage.work_user_data(user, &ids).await?;
            for work in page {
                if state.get(&work.id).is_some_and(|data| data.played)
                    || playable_sources(storage, &work).await?.is_empty()
                {
                    continue;
                }
                ranked.push((
                    rank,
                    SubscribedEpisode {
                        series_id: sub.series_id,
                        work,
                    },
                ));
                rank += 1;
                if rank == sub.episode_count {
                    break;
                }
            }
            if last_page || next <= after {
                break;
            }
            after = next;
        }
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    Ok(ranked.into_iter().map(|(_, episode)| episode).collect())
}

/// What a mark can prepare without changing when the mark ends.
#[derive(Debug)]
pub enum MarkedWorks {
    /// The mark has no unwatched works left.
    Complete,
    /// The marked work or all remaining unwatched episodes are out of reach.
    Blocked,
    /// Accessible works the mark wants to prepare, in viewing order.
    Pending(Vec<Work>),
}

/// Select the marked title, or the next `lookahead_episodes + 1` accessible
/// episodes of a series or season. A title watched before `marked_at` is still
/// wanted for a rewatch. Inaccessible episodes don't use a slot or end a mark.
pub async fn marked_works(
    storage: &dyn Storage,
    user: UserId,
    work: &Work,
    marked_at: OffsetDateTime,
    lookahead_episodes: u32,
) -> StorageResult<MarkedWorks> {
    const PAGE: u32 = 50;
    if !storage.user_can_access_work(user, work.id).await? {
        return Ok(MarkedWorks::Blocked);
    }
    let unwatched = async |candidate: &Work| -> StorageResult<bool> {
        let data = storage
            .user_data(user, PlayTarget::Work(candidate.id))
            .await?;
        Ok(!data.played || data.last_played.is_none_or(|at| at < marked_at))
    };
    let (series, season) = match work.kind {
        WorkKind::Series => (work.id, None),
        WorkKind::Season => match work.parent_id {
            Some(series) => (series, Some(work)),
            None => return Ok(MarkedWorks::Complete),
        },
        _ if unwatched(work).await? => return Ok(MarkedWorks::Pending(vec![work.clone()])),
        _ => return Ok(MarkedWorks::Complete),
    };
    let wanted = lookahead_episodes as usize + 1;
    let mut found = Vec::new();
    let mut blocked_unwatched = false;
    let mut after = (
        season.map_or(0, |season| season.index_number.unwrap_or(0)),
        0,
    );
    'pages: loop {
        let page = storage
            .episodes_after(series, after.0, after.1, PAGE)
            .await?;
        let Some(last) = page.last() else {
            break;
        };
        after = (
            last.parent_index.unwrap_or(after.0),
            last.index_end.or(last.index_number).unwrap_or(after.1),
        );
        let full_page = page.len() == PAGE as usize;
        let accessible = accessible_ids(storage, user, &page).await?;
        for episode in page {
            if season.is_some_and(|season| episode.parent_id != Some(season.id)) {
                break 'pages;
            }
            if !accessible.contains(&episode.id) {
                if !blocked_unwatched {
                    blocked_unwatched = unwatched(&episode).await?;
                }
                continue;
            }
            if unwatched(&episode).await? {
                found.push(episode);
                if found.len() == wanted {
                    return Ok(MarkedWorks::Pending(found));
                }
            }
        }
        if !full_page {
            break;
        }
    }
    Ok(if !found.is_empty() {
        MarkedWorks::Pending(found)
    } else if blocked_unwatched {
        MarkedWorks::Blocked
    } else {
        MarkedWorks::Complete
    })
}

/// The `limit` episodes after `episode`; empty for anything but an episode.
async fn following_episodes(
    storage: &dyn Storage,
    episode: &Work,
    limit: u32,
) -> StorageResult<Vec<Work>> {
    if episode.kind != WorkKind::Episode || limit == 0 {
        return Ok(Vec::new());
    }
    let Some(season) = episode.parent_id else {
        return Ok(Vec::new());
    };
    let Some(series) = storage.get_work(season).await?.and_then(|s| s.parent_id) else {
        return Ok(Vec::new());
    };
    let number = episode
        .index_end
        .or(episode.index_number)
        .unwrap_or_default();
    storage
        .episodes_after(
            series,
            episode.parent_index.unwrap_or_default(),
            number,
            limit,
        )
        .await
}

/// The files a viewer of `work` would play, in part order: its first edition's
/// parts, each as its tallest version when a part has several.
pub async fn playable_sources(storage: &dyn Storage, work: &Work) -> StorageResult<Vec<MediaFile>> {
    let Some(edition) = storage.editions_for_work(work.id).await?.into_iter().next() else {
        return Ok(Vec::new());
    };
    let height = |media: &MediaFile| {
        ProbeReport::deserialize(&media.probe.0)
            .ok()
            .and_then(|probe| probe.video.map(|video| video.height))
            .unwrap_or(0)
    };
    let mut parts: Vec<MediaFile> = Vec::new();
    for media in storage.media_files_for_edition(edition.id).await? {
        match parts
            .iter_mut()
            .find(|part| part.part_index == media.part_index)
        {
            Some(existing) if height(&media) > height(existing) => *existing = media,
            Some(_) => {}
            None => parts.push(media),
        }
    }
    parts.sort_by_key(|part| part.part_index);
    Ok(parts)
}
