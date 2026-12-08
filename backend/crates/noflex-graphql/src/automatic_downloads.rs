// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use async_graphql::{Context, Error, InputObject, Object, Result, SimpleObject};
use noflex_auth::Principal;
use noflex_core::{DeviceId, UserId, WorkId, WorkKind};
use noflex_storage::{
    Storage,
    domain::{Device, DeviceSeriesSubscription, UserData, Work},
    error::{StorageError, StorageResult},
};
use noflex_transcoder::ClientCapabilities;
use time::OffsetDateTime;
use tokio::sync::Notify;

use crate::{
    devices::{SmartDownload, owned_device, predicted_downloads},
    error::gql_err,
    playback_session::PlaybackSessionService,
    smart::{playable_sources, regular_episode_of, select_subscribed_episodes, visible_works},
    storage,
    users::authed_principal,
};

const MAX_HELD: usize = 512;
// Bound the signed file offers, not the desired IDs or the client's byte budget.
const MAX_OFFERED_FILES: usize = 512;

#[derive(SimpleObject)]
struct SeriesDownloadSubscription {
    series_id: WorkId,
    episode_count: u32,
    paused: bool,
    series: Work,
}

impl SeriesDownloadSubscription {
    fn new(sub: DeviceSeriesSubscription, series: Work) -> Self {
        Self {
            series_id: sub.series_id,
            episode_count: sub.episode_count,
            paused: sub.paused,
            series,
        }
    }
}

#[derive(InputObject)]
struct HeldDownloadInput {
    work_id: WorkId,
    subscription_series_id: Option<WorkId>,
}

#[derive(SimpleObject)]
struct AutomaticDownloadCandidate {
    work_id: WorkId,
    subscription_series_id: Option<WorkId>,
    /// All parts or none. An empty list doesn't retract this candidate.
    files: Vec<SmartDownload>,
}

#[derive(SimpleObject)]
struct HeldDownloadStatus {
    work_id: WorkId,
    /// Completion time, only while the held work is still marked played.
    played_at: Option<OffsetDateTime>,
    /// The verified subscription that supplied this copy no longer exists.
    unsubscribed: bool,
}

#[derive(SimpleObject)]
struct AutomaticDownloadPlan {
    downloads_allowed: bool,
    predictive_enabled: bool,
    wifi_only: bool,
    budget_bytes: Option<u64>,
    /// Server time for comparing `held.playedAt`, even when downloads are off.
    as_of: OffsetDateTime,
    candidates: Vec<AutomaticDownloadCandidate>,
    /// Checked copies only. A missing entry never authorizes replacement or removal.
    held: Vec<HeldDownloadStatus>,
}

/// Per-device automatic download reads.
#[derive(Default)]
pub(crate) struct AutomaticDownloadsQuery;

#[Object]
impl AutomaticDownloadsQuery {
    /// The caller's visible series subscriptions on this device, including paused ones.
    async fn device_series_subscriptions(
        &self,
        ctx: &Context<'_>,
        device_id: DeviceId,
    ) -> Result<Vec<SeriesDownloadSubscription>> {
        let storage = storage(ctx)?;
        let user = authed_principal(ctx)?.user_id;
        let device = owned_device(storage, user, device_id).await?;
        let subscriptions = subscriptions(storage, &device).await?;
        let ids = subscriptions
            .iter()
            .map(|sub| sub.series_id)
            .collect::<Vec<_>>();
        let visible = storage
            .accessible_work_ids(user, &ids)
            .await
            .map_err(gql_err)?;
        let mut series: HashMap<_, _> = storage
            .get_works(&visible)
            .await
            .map_err(gql_err)?
            .into_iter()
            .filter(|work| work.kind == WorkKind::Series)
            .map(|work| (work.id, work))
            .collect();
        Ok(subscriptions
            .into_iter()
            .filter_map(|sub| {
                let work = series.remove(&sub.series_id)?;
                Some(SeriesDownloadSubscription::new(sub, work))
            })
            .collect())
    }

    /// Desired works and positive cleanup signals for up to 512 held works on this device.
    #[graphql(complexity = "512 + child_complexity")]
    async fn automatic_download_plan(
        &self,
        ctx: &Context<'_>,
        device_id: DeviceId,
        held: Vec<HeldDownloadInput>,
    ) -> Result<AutomaticDownloadPlan> {
        Box::pin(automatic_download_plan(ctx, device_id, held)).await
    }
}

/// Changes to a device's explicit series subscriptions.
#[derive(Default)]
pub(crate) struct AutomaticDownloadsMutation;

#[Object]
impl AutomaticDownloadsMutation {
    /// Keep the next 1 to 20 unwatched episodes of a series on the caller's device.
    async fn set_device_series_subscription(
        &self,
        ctx: &Context<'_>,
        device_id: DeviceId,
        series_id: WorkId,
        episode_count: i32,
        #[graphql(default_with = "Some(false)")] paused: Option<bool>,
    ) -> Result<SeriesDownloadSubscription> {
        let storage = storage(ctx)?;
        let user = authed_principal(ctx)?.user_id;
        owned_device(storage, user, device_id).await?;
        let series = visible_series(storage.as_ref(), user, series_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| Error::new("series not found"))?;
        if !(1..=20).contains(&episode_count) {
            return Err(Error::new("episode count must be 1 to 20"));
        }
        let sub = DeviceSeriesSubscription {
            device_id,
            series_id,
            episode_count: episode_count as u32,
            paused: paused.unwrap_or_default(),
        };
        match storage.set_device_series_subscription(user, &sub).await {
            Ok(()) => (),
            Err(StorageError::NotFound) => return Err(Error::new("device or series not found")),
            Err(error) => return Err(gql_err(error)),
        }
        wake(ctx);
        Ok(SeriesDownloadSubscription::new(sub, series))
    }

    /// Stop keeping upcoming episodes of a series on the caller's device.
    async fn remove_device_series_subscription(
        &self,
        ctx: &Context<'_>,
        device_id: DeviceId,
        series_id: WorkId,
    ) -> Result<bool> {
        let storage = storage(ctx)?;
        let user = authed_principal(ctx)?.user_id;
        owned_device(storage, user, device_id).await?;
        let removed = storage
            .remove_device_series_subscription(user, device_id, series_id)
            .await
            .map_err(gql_err)?;
        if removed {
            wake(ctx);
        }
        Ok(removed)
    }
}

fn wake(ctx: &Context<'_>) {
    if let Some(wake) = ctx.data_opt::<Arc<Notify>>() {
        wake.notify_one();
    }
}

async fn visible_series(
    storage: &dyn Storage,
    user: UserId,
    id: WorkId,
) -> StorageResult<Option<Work>> {
    let series = storage
        .get_work(id)
        .await?
        .filter(|work| work.kind == WorkKind::Series);
    if series.is_some() && storage.user_can_access_work(user, id).await? {
        return Ok(series);
    }
    Ok(None)
}

async fn subscriptions(
    storage: &Arc<dyn Storage>,
    device: &Device,
) -> Result<Vec<DeviceSeriesSubscription>> {
    let subscriptions = storage
        .device_series_subscriptions(device.id)
        .await
        .map_err(gql_err)?;
    // The id can be registered by someone else after the original device is removed.
    let current = owned_device(storage, device.user_id, device.id).await?;
    if current.created_at != device.created_at {
        return Err(Error::new("device not found"));
    }
    Ok(subscriptions)
}

async fn automatic_download_plan(
    ctx: &Context<'_>,
    device_id: DeviceId,
    held: Vec<HeldDownloadInput>,
) -> Result<AutomaticDownloadPlan> {
    let storage = storage(ctx)?;
    let principal = authed_principal(ctx)?;
    let device = owned_device(storage, principal.user_id, device_id).await?;
    if held.len() > MAX_HELD {
        return Err(Error::new("at most 512 held works are allowed"));
    }
    let downloads_allowed = storage.downloads_allowed().await.map_err(gql_err)?;
    let mut plan = AutomaticDownloadPlan {
        downloads_allowed,
        predictive_enabled: device.smart_downloads,
        wifi_only: device.downloads_wifi_only,
        budget_bytes: device.download_budget_bytes,
        as_of: OffsetDateTime::now_utc(),
        candidates: Vec::new(),
        held: Vec::new(),
    };
    if !downloads_allowed {
        return Ok(plan);
    }

    let subscriptions = subscriptions(storage, &device).await?;
    let storage = storage.as_ref();
    let subscribed = select_subscribed_episodes(storage, &device, &subscriptions)
        .await
        .map_err(gql_err)?;
    let mut seen = HashSet::new();
    let mut desired: Vec<_> = subscribed
        .into_iter()
        .filter(|episode| seen.insert(episode.work.id))
        .map(|episode| (episode.work, Some(episode.series_id)))
        .collect();
    if device.smart_downloads {
        let predicted = predicted_downloads(ctx, storage, principal).await?;
        let ids = predicted.iter().map(|work| work.id).collect::<Vec<_>>();
        let played = storage
            .work_user_data(device.user_id, &ids)
            .await
            .map_err(gql_err)?;
        desired.extend(
            predicted
                .into_iter()
                .filter(|work| {
                    !played.get(&work.id).is_some_and(|state| state.played) && seen.insert(work.id)
                })
                .map(|work| (work, None)),
        );
    }

    let service = ctx.data_opt::<Arc<dyn PlaybackSessionService>>();
    let capabilities = serde_json::from_value::<ClientCapabilities>(device.capabilities.0).ok();
    let mut slots = MAX_OFFERED_FILES;
    for (work, subscription_series_id) in desired {
        let files = match (service, &capabilities) {
            (Some(service), Some(capabilities)) if slots != 0 => {
                offer_files(
                    storage,
                    service.as_ref(),
                    principal,
                    capabilities,
                    &work,
                    plan.budget_bytes,
                    slots,
                )
                .await?
            }
            _ => Vec::new(),
        };
        slots -= files.len();
        plan.candidates.push(AutomaticDownloadCandidate {
            work_id: work.id,
            subscription_series_id,
            files,
        });
    }
    plan.held = held_status(storage, device.user_id, &held, &subscriptions)
        .await
        .map_err(gql_err)?;
    Ok(plan)
}

async fn offer_files(
    storage: &dyn Storage,
    service: &dyn PlaybackSessionService,
    principal: Principal,
    capabilities: &ClientCapabilities,
    work: &Work,
    cap: Option<u64>,
    slots: usize,
) -> Result<Vec<SmartDownload>> {
    let parts = playable_sources(storage, work).await.map_err(gql_err)?;
    if parts.len() > slots {
        return Ok(Vec::new());
    }
    let mut remaining = cap.unwrap_or(u64::MAX);
    let mut files = Vec::with_capacity(parts.len());
    for media in parts {
        let Some(file) = service
            .smart_download(
                principal.user_id,
                principal.session_id,
                &media,
                capabilities,
            )
            .await
            .map_err(gql_err)?
        else {
            return Ok(Vec::new());
        };
        let Some(left) = remaining.checked_sub(file.size_bytes) else {
            return Ok(Vec::new());
        };
        remaining = left;
        files.push(SmartDownload {
            work: work.clone(),
            part_index: media.part_index,
            url: file.url,
            size_bytes: file.size_bytes,
            optimized: file.optimized,
            subtitles: file.subtitles,
        });
    }
    Ok(files)
}

impl HeldDownloadStatus {
    fn neutral(work_id: WorkId) -> Self {
        Self {
            work_id,
            played_at: None,
            unsubscribed: false,
        }
    }

    fn apply_play_state(&mut self, state: Option<&UserData>) -> bool {
        if let Some(state) = state.filter(|state| state.played) {
            self.played_at = state.played_at;
            // Without a completion date, the client's grace period can't be checked.
            return self.played_at.is_some();
        }
        true
    }
}

/// No signal is inferred from a work's absence from `candidates`, including
/// when it's too big, unready or outside the current episode window.
async fn held_status(
    storage: &dyn Storage,
    user: UserId,
    held: &[HeldDownloadInput],
    subscriptions: &[DeviceSeriesSubscription],
) -> StorageResult<Vec<HeldDownloadStatus>> {
    let ids: HashSet<_> = held
        .iter()
        .flat_map(|input| [Some(input.work_id), input.subscription_series_id])
        .flatten()
        .collect();
    let ids = ids.into_iter().collect::<Vec<_>>();
    let mut works = visible_works(storage, user, &ids).await?;
    let parents: HashSet<_> = held
        .iter()
        .filter(|input| input.subscription_series_id.is_some())
        .filter_map(|input| works.get(&input.work_id)?.parent_id)
        .filter(|id| !works.contains_key(id))
        .collect();
    let parents = parents.into_iter().collect::<Vec<_>>();
    works.extend(visible_works(storage, user, &parents).await?);
    let subscriptions: HashMap<_, _> = subscriptions
        .iter()
        .map(|sub| (sub.series_id, sub.paused))
        .collect();
    let mut seen = HashSet::new();
    let duplicate: HashSet<_> = held
        .iter()
        .map(|input| input.work_id)
        .filter(|id| !seen.insert(*id))
        .collect();
    let mut statuses: Vec<_> = held
        .iter()
        .filter_map(|input| {
            let mut status = HeldDownloadStatus::neutral(input.work_id);
            let work = works.get(&input.work_id)?;
            if duplicate.contains(&input.work_id) {
                return None;
            }
            if let Some(series_id) = input.subscription_series_id {
                let series = works.get(&series_id)?;
                let season = work.parent_id.and_then(|id| works.get(&id))?;
                if !regular_episode_of(work, season, series)
                    || subscriptions.get(&series_id) == Some(&true)
                {
                    return None;
                }
                status.unsubscribed = !subscriptions.contains_key(&series_id);
            }
            Some(status)
        })
        .collect();
    let checked = statuses
        .iter()
        .map(|status| status.work_id)
        .collect::<Vec<_>>();
    let state = storage.work_user_data(user, &checked).await?;
    statuses.retain_mut(|status| status.apply_play_state(state.get(&status.work_id)));
    Ok(statuses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_undated_play_omits_even_a_verified_unsubscribe() {
        let mut status = HeldDownloadStatus {
            unsubscribed: true,
            ..HeldDownloadStatus::neutral(WorkId::new())
        };
        let mut state = UserData {
            played: true,
            ..UserData::default()
        };
        assert!(!status.apply_play_state(Some(&state)));

        state.played_at = Some(OffsetDateTime::UNIX_EPOCH);
        assert!(status.apply_play_state(Some(&state)));
        assert_eq!(status.played_at, state.played_at);
    }
}
