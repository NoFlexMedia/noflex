// SPDX-License-Identifier: AGPL-3.0-only
//
// Remote recap, intro and credits markers: asking the `segments` plugins for
// an edition, in the administrator's provider order, checking the answer
// against the edition's runtime, and keeping it as the edition's remote
// segments. A provider that can't answer never costs the edition what an
// earlier one found.

use std::sync::Arc;

use noflex_core::{EditionId, ExternalId, Segment, SegmentKind, WorkKind};
use noflex_segments::remote::{RemoteRange, accept};
use noflex_storage::{
    Storage, StorageError,
    domain::{SegmentFetch, SegmentFetchOutcome},
};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::{
    HookKind, MetadataService, PluginId, ProviderError, integration_hooks::seg, plugin_types,
    registry::to_wit_kind,
};

/// The integration setting key [`SegmentSettings`] are saved under.
pub const SETTINGS_KEY: &str = "segments";

/// When the server's own detection runs beside marker providers.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, async_graphql::Enum,
)]
#[serde(rename_all = "snake_case")]
pub enum LocalDetection {
    /// Always; a provider's markers outrank what it finds.
    #[default]
    Always,
    /// Only for what no provider has markers for, once providers have
    /// answered; like [`Self::Always`] while none is loaded.
    Fallback,
    Off,
}

/// How an administrator set marker providers and detection up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, async_graphql::SimpleObject)]
#[serde(default, rename_all = "camelCase")]
#[graphql(name = "SegmentSettings")]
pub struct SegmentSettings {
    /// Ask marker provider plugins at all.
    pub remote: bool,
    pub local_detection: LocalDetection,
    /// Days before asking again about an edition a provider had markers for.
    pub refresh_found_days: u32,
    /// Days before asking again about one no provider knew.
    pub refresh_unknown_days: u32,
}

impl Default for SegmentSettings {
    fn default() -> Self {
        Self {
            remote: true,
            local_detection: LocalDetection::Always,
            refresh_found_days: 30,
            refresh_unknown_days: 7,
        }
    }
}

impl SegmentSettings {
    /// The saved settings, or the defaults when none are saved or they no
    /// longer parse.
    ///
    /// # Errors
    /// Storage failing to read them.
    pub async fn load(storage: &dyn Storage) -> Result<Self, StorageError> {
        Ok(storage
            .integration_setting(SETTINGS_KEY)
            .await?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default())
    }

    /// Save these settings.
    ///
    /// # Errors
    /// Storage failing to write them.
    pub async fn save(&self, storage: &dyn Storage) -> Result<(), StorageError> {
        let raw = serde_json::to_string(self).map_err(|e| StorageError::Backend(Box::new(e)))?;
        storage.set_integration_setting(SETTINGS_KEY, &raw).await
    }
}

/// Why an edition couldn't be asked about at all.
#[derive(Debug, thiserror::Error)]
pub enum SegmentFetchError {
    #[error("edition not found")]
    NotFound,
    #[error("only films and episodes with a known runtime have markers")]
    NotTimeable,
    #[error("its title is still being matched")]
    Matching,
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// A release a little newer than this may gain markers any day.
const RECENT: Duration = Duration::days(60);
/// The longest a failing edition waits before it's asked again.
const MAX_BACKOFF: Duration = Duration::days(1);

/// Asks marker providers about editions and keeps their answers.
pub struct SegmentProviders {
    storage: Arc<dyn Storage>,
    metadata: Arc<MetadataService>,
}

impl SegmentProviders {
    pub fn new(storage: Arc<dyn Storage>, metadata: Arc<MetadataService>) -> Self {
        Self { storage, metadata }
    }

    /// Whether any marker provider is loaded.
    pub fn any(&self) -> bool {
        self.metadata.has_exporters(HookKind::Segments)
    }

    /// Ask the providers about `edition` now, best first, keep the first
    /// usable answer as its remote segments, and record when to ask again.
    /// Every provider not knowing it replaces what an earlier answer said;
    /// every provider failing keeps it.
    ///
    /// # Errors
    /// [`SegmentFetchError::NotTimeable`] for anything but a film or an
    /// episode with a runtime; [`SegmentFetchError::Matching`], recording
    /// nothing, while its work is being added or matched
    /// ([`IndexingProgress::stage`](noflex_storage::indexing::IndexingProgress::stage)),
    /// as providers know it only by the ids matching gives it; storage
    /// failing.
    pub async fn fetch(
        &self,
        edition: EditionId,
        settings: &SegmentSettings,
    ) -> Result<SegmentFetch, SegmentFetchError> {
        let (query, kind, runtime_ms, released) = self.query_for(edition).await?;
        let previous = self.storage.segment_fetch(edition).await?;
        let now = OffsetDateTime::now_utc();
        let candidates = self
            .metadata
            .candidates(HookKind::Segments, kind, None)
            .await;
        let mut failure: Option<(String, ProviderError)> = None;
        let mut answered = false;
        for id in candidates {
            let Some(plugin) = self.metadata.registry().get_plugin(&id) else {
                continue;
            };
            let outcome = plugin.call_segments(query.clone()).await;
            let answer = match outcome {
                Ok(Ok(answer)) => answer,
                Ok(Err(e)) => {
                    let error = provider_error(e);
                    if error == ProviderError::NotFound {
                        answered = true;
                    } else {
                        tracing::debug!(plugin = %id, edition = %edition, %error, "segment fetch failed");
                        failure.get_or_insert((id.0.clone(), error));
                    }
                    continue;
                }
                Err(e) => {
                    failure.get_or_insert((id.0.clone(), ProviderError::from(e)));
                    continue;
                }
            };
            answered = true;
            let segments = from_answer(&answer, runtime_ms);
            if segments.iter().all(|s| s.end_ms == 0) {
                continue;
            }
            let fetch = SegmentFetch {
                edition_id: edition,
                provider: Some(id.0.clone()),
                provider_name: Some(plugin.manifest.display_name.clone()),
                provider_url: plugin
                    .manifest
                    .homepage
                    .clone()
                    .filter(|u| u.starts_with("https://") || u.starts_with("http://")),
                fetched_at: now,
                next_fetch_at: now + Duration::days(i64::from(settings.refresh_found_days.max(1))),
                outcome: SegmentFetchOutcome::Found,
                failures: 0,
                message: None,
            };
            self.storage
                .record_segment_fetch(&fetch, Some(&segments))
                .await?;
            return Ok(fetch);
        }
        let fetch = if answered || failure.is_none() {
            // A recent release gains markers quickly; ask again sooner.
            let days = if released.is_some_and(|date| now - date < RECENT) {
                1
            } else {
                i64::from(settings.refresh_unknown_days.max(1))
            };
            let fetch = SegmentFetch {
                edition_id: edition,
                provider: None,
                provider_name: None,
                provider_url: None,
                fetched_at: now,
                next_fetch_at: now + Duration::days(days),
                outcome: SegmentFetchOutcome::Unknown,
                failures: 0,
                message: None,
            };
            self.storage.record_segment_fetch(&fetch, Some(&[])).await?;
            fetch
        } else {
            let (provider, error) =
                failure.unwrap_or_else(|| (String::new(), ProviderError::NotFound));
            let failures = previous
                .as_ref()
                .map_or(0, |p| p.failures)
                .saturating_add(1);
            let wait = match &error {
                ProviderError::RateLimited { retry_after_secs } => {
                    Duration::seconds(i64::from(*retry_after_secs).max(60))
                }
                _ => Duration::hours(1)
                    .checked_mul(1 << failures.min(5))
                    .unwrap_or(MAX_BACKOFF)
                    .min(MAX_BACKOFF),
            };
            let (kept, kept_name, kept_url) = previous
                .map(|p| (p.provider, p.provider_name, p.provider_url))
                .unwrap_or_default();
            let fetch = SegmentFetch {
                edition_id: edition,
                provider: kept,
                provider_name: kept_name,
                provider_url: kept_url,
                fetched_at: now,
                next_fetch_at: now + wait,
                outcome: SegmentFetchOutcome::Failed,
                failures,
                message: Some(format!("{provider}: {error}")),
            };
            self.storage.record_segment_fetch(&fetch, None).await?;
            fetch
        };
        Ok(fetch)
    }

    /// What a provider is asked about `edition`: its work's ids, and for an
    /// episode its series' ids and numbers. Also the work's kind, the
    /// edition's runtime and the work's release date.
    async fn query_for(
        &self,
        edition: EditionId,
    ) -> Result<(seg::SegmentQuery, WorkKind, i64, Option<OffsetDateTime>), SegmentFetchError> {
        let edition = self
            .storage
            .get_edition(edition)
            .await?
            .ok_or(SegmentFetchError::NotFound)?;
        let work = self
            .storage
            .get_work(edition.work_id)
            .await?
            .ok_or(SegmentFetchError::NotFound)?;
        let runtime_ms = edition.runtime_ms.ok_or(SegmentFetchError::NotTimeable)?;
        if !matches!(work.kind, WorkKind::Movie | WorkKind::Episode) {
            return Err(SegmentFetchError::NotTimeable);
        }
        if self.metadata.indexing().stage(&work).is_some() {
            return Err(SegmentFetchError::Matching);
        }
        let mut series_ids: Vec<ExternalId> = Vec::new();
        let (mut season, mut episode) = (None, None);
        if work.kind == WorkKind::Episode {
            episode = work.index_number.and_then(|n| u32::try_from(n).ok());
            let season_work = match work.parent_id {
                Some(id) => self.storage.get_work(id).await?,
                None => None,
            };
            season = work
                .parent_index
                .or_else(|| season_work.as_ref().and_then(|s| s.index_number))
                .and_then(|n| u32::try_from(n).ok());
            if let Some(series) = match season_work.as_ref().and_then(|s| s.parent_id) {
                Some(id) => self.storage.get_work(id).await?,
                None => None,
            } {
                series_ids = series.external_ids;
            }
        }
        let released = work.release_date.as_deref().and_then(|date| {
            time::Date::parse(
                date.get(..10).unwrap_or(date),
                &time::macros::format_description!("[year]-[month]-[day]"),
            )
            .ok()
            .map(|d| d.midnight().assume_utc())
        });
        let edition_name = (edition.name != "Default").then(|| edition.name.clone());
        let query = seg::SegmentQuery {
            kind: to_wit_kind(work.kind),
            external_ids: to_wit_ids(&work.external_ids),
            series_external_ids: to_wit_ids(&series_ids),
            season,
            episode,
            title: work.title.clone(),
            duration_ms: runtime_ms,
            edition_name,
        };
        Ok((query, work.kind, runtime_ms, released))
    }
}

/// The segments of `answer` that fit an edition `runtime_ms` long.
fn from_answer(answer: &seg::SegmentsAnswer, runtime_ms: i64) -> Vec<Segment> {
    let ranges: Vec<RemoteRange> = answer
        .segments
        .iter()
        .map(|s| RemoteRange {
            kind: kind_of(s.kind),
            start_ms: s.start_ms,
            end_ms: s.end_ms,
        })
        .collect();
    let absent: Vec<SegmentKind> = answer.absent.iter().map(|&k| kind_of(k)).collect();
    accept(&ranges, &absent, runtime_ms, answer.matched_duration_ms)
}

fn kind_of(kind: seg::SegmentKind) -> SegmentKind {
    match kind {
        seg::SegmentKind::Recap => SegmentKind::Recap,
        seg::SegmentKind::Intro => SegmentKind::Intro,
        seg::SegmentKind::Credits => SegmentKind::Credits,
        seg::SegmentKind::Preview => SegmentKind::Preview,
    }
}

/// The plugin a provider id names, for crediting; `None` when it's gone.
pub fn provider_name(registry: &crate::PluginRegistry, id: &str) -> Option<String> {
    registry
        .get_plugin(&PluginId(id.to_string()))
        .map(|p| p.manifest.display_name.clone())
}

/// Ids as plugins take them.
pub(crate) fn to_wit_ids(ids: &[ExternalId]) -> Vec<plugin_types::ExternalId> {
    ids.iter().map(crate::registry::to_wit_id).collect()
}

/// A plugin's error as callers compare and show it.
pub(crate) fn provider_error(error: plugin_types::PluginError) -> ProviderError {
    use plugin_types::PluginError as E;
    match error {
        E::RateLimited(retry_after_secs) => ProviderError::RateLimited { retry_after_secs },
        E::Unavailable(m) => ProviderError::Unavailable(m),
        E::NotFound => ProviderError::NotFound,
        E::BadInput(m) | E::Internal(m) | E::Trapped(m) | E::CapabilityDenied(m) => {
            ProviderError::Failed(m)
        }
    }
}
