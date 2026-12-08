// SPDX-License-Identifier: AGPL-3.0-only
//
// An administrator's corrections to an edition's recap, intro, credits and
// preview, and asking for them to be detected again; and to its chapters,
// which a player already playing the edition follows (`chapters_stream`).

use std::{pin::Pin, sync::Arc};

use async_graphql::{Context, InputObject, Object};
use futures::Stream;
use noflex_core::{DomainEvent, DomainEventBus, EditionId, Segment, SegmentKind, SegmentSource};
use noflex_plugin_host::segment_providers::{LocalDetection, SegmentProviders, SegmentSettings};
use noflex_storage::{
    Storage, StorageError,
    domain::{Chapter, ChaptersSource, Edition},
};
use tokio::sync::{Notify, broadcast::error::RecvError};

use crate::{access, metadata::notify_metadata_changed};

/// Wakes the server's segment detection. Absent where nothing detects, as in
/// tests; asking to detect again then only forgets what was printed.
#[derive(Clone)]
pub struct SegmentDetection(pub Arc<Notify>);

/// Marker providers, and what wakes their sweep.
#[derive(Clone)]
pub struct SegmentProvidersHandle {
    pub providers: Arc<SegmentProviders>,
    pub wake: Arc<Notify>,
}

/// A change to [`SegmentSettings`]; fields left out keep their value.
#[derive(InputObject, Default)]
struct SegmentSettingsInput {
    remote: Option<bool>,
    local_detection: Option<LocalDetection>,
    refresh_found_days: Option<u32>,
    refresh_unknown_days: Option<u32>,
}

#[derive(Default)]
pub(crate) struct SegmentsQuery;

#[Object]
impl SegmentsQuery {
    /// How marker providers and the server's own detection are set up.
    /// Admin only.
    async fn segment_settings(&self, ctx: &Context<'_>) -> async_graphql::Result<SegmentSettings> {
        access::require_admin(ctx)?;
        SegmentSettings::load(storage(ctx)?.as_ref())
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "reading segment settings failed");
                async_graphql::Error::new("couldn't read the settings")
            })
    }
}

/// A segment an administrator marks by hand.
#[derive(InputObject)]
struct SegmentInput {
    kind: SegmentKind,
    start_ms: i64,
    /// Exclusive; at most the edition's runtime.
    end_ms: i64,
}

/// A chapter an administrator sets by hand.
#[derive(InputObject)]
struct ChapterInput {
    position_ms: i64,
    title: Option<String>,
}

#[derive(Default)]
pub(crate) struct SegmentsMutation;

#[Object]
impl SegmentsMutation {
    /// Replace what an administrator has marked on `editionId`. Each kind
    /// marked shows instead of whatever was found for it, and each kind in
    /// `without` shows none, however detection disagrees. Empty lists hand
    /// every kind back to detection. Segments of one kind mustn't overlap,
    /// nor run past the runtime. Admin only.
    async fn set_edition_segments(
        &self,
        ctx: &Context<'_>,
        edition_id: EditionId,
        segments: Vec<SegmentInput>,
        #[graphql(default)] without: Vec<SegmentKind>,
    ) -> async_graphql::Result<Edition> {
        access::require_admin(ctx)?;
        let storage = storage(ctx)?;
        let edition = edition(storage, edition_id).await?;
        let segments: Vec<Segment> = segments
            .into_iter()
            .map(|s| Segment {
                kind: s.kind,
                source: SegmentSource::Manual,
                start_ms: s.start_ms,
                end_ms: s.end_ms,
            })
            .chain(without.into_iter().map(|kind| Segment {
                kind,
                source: SegmentSource::Manual,
                start_ms: 0,
                end_ms: 0,
            }))
            .collect();
        if let Some(runtime) = edition.runtime_ms
            && segments.iter().any(|s| s.end_ms > runtime)
        {
            return Err(async_graphql::Error::new("a segment runs past the end"));
        }
        storage
            .replace_edition_segments(edition_id, SegmentSource::Manual, &segments)
            .await
            .map_err(|e| match e {
                StorageError::InvalidInput(message) => async_graphql::Error::new(message),
                other => {
                    tracing::warn!(edition = %edition_id, error = %other, "set segments failed");
                    async_graphql::Error::new("couldn't save the segments")
                }
            })?;
        Ok(edition)
    }

    /// Replace `editionId`'s chapters with an administrator's, which no
    /// scan or metadata provider replaces (`chaptersSource` `MANUAL`).
    /// Chapters start in order, at 0 or later and before the runtime. An
    /// empty list hands the chapters back to the files and providers, which
    /// fill them when the book next changes or is matched. Admin only.
    async fn set_edition_chapters(
        &self,
        ctx: &Context<'_>,
        edition_id: EditionId,
        chapters: Vec<ChapterInput>,
    ) -> async_graphql::Result<Edition> {
        access::require_admin(ctx)?;
        let storage = storage(ctx)?;
        let edition = edition(storage, edition_id).await?;
        let chapters: Vec<Chapter> = chapters
            .into_iter()
            .map(|c| Chapter {
                position_ms: c.position_ms,
                title: c
                    .title
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty()),
            })
            .collect();
        if chapters.iter().any(|c| c.position_ms < 0)
            || chapters
                .windows(2)
                .any(|pair| pair[1].position_ms <= pair[0].position_ms)
        {
            return Err(async_graphql::Error::new(
                "chapters must start in order, at 0 or later",
            ));
        }
        if let Some(runtime) = edition.runtime_ms
            && chapters.iter().any(|c| c.position_ms >= runtime)
        {
            return Err(async_graphql::Error::new("a chapter starts past the end"));
        }
        let source = if chapters.is_empty() {
            ChaptersSource::File
        } else {
            ChaptersSource::Manual
        };
        storage
            .set_edition_chapters(
                edition_id,
                &chapters,
                source,
                &[
                    ChaptersSource::File,
                    ChaptersSource::Provider,
                    ChaptersSource::Manual,
                ],
            )
            .await
            .map_err(|e| {
                tracing::warn!(edition = %edition_id, error = %e, "set chapters failed");
                async_graphql::Error::new("couldn't save the chapters")
            })?;
        // A player already playing the book follows its chapters through this.
        if let Ok(Some(work)) = storage.get_work(edition.work_id).await {
            notify_metadata_changed(ctx, &work);
        }
        self::edition(storage, edition_id).await
    }

    /// Detect `editionId`'s segments again: its audio is printed afresh and
    /// its series compared again, and its picture searched for credits, in
    /// the background. What it shows stays
    /// until then, and an administrator's own segments outrank whatever is
    /// found. Admin only.
    async fn detect_edition_segments(
        &self,
        ctx: &Context<'_>,
        edition_id: EditionId,
    ) -> async_graphql::Result<Edition> {
        access::require_admin(ctx)?;
        let storage = storage(ctx)?;
        let edition = edition(storage, edition_id).await?;
        let forgotten = match storage.delete_audio_prints(edition_id).await {
            Ok(()) => storage.delete_video_scans(edition_id).await,
            Err(e) => Err(e),
        };
        forgotten.map_err(|e| {
            tracing::warn!(edition = %edition_id, error = %e, "forgetting segment detection failed");
            async_graphql::Error::new("couldn't start detection")
        })?;
        if let Some(SegmentDetection(wake)) = ctx.data_opt::<SegmentDetection>() {
            wake.notify_one();
        }
        Ok(edition)
    }
}

#[derive(Default)]
pub(crate) struct SegmentProvidersMutation;

#[Object]
impl SegmentProvidersMutation {
    /// Change how marker providers and detection are set up. Turning
    /// providers on, or changing how often they're asked, starts a sweep.
    /// Admin only.
    async fn set_segment_settings(
        &self,
        ctx: &Context<'_>,
        input: SegmentSettingsInput,
    ) -> async_graphql::Result<SegmentSettings> {
        access::require_admin(ctx)?;
        let storage = storage(ctx)?;
        let mut settings = SegmentSettings::load(storage.as_ref())
            .await
            .map_err(|_| async_graphql::Error::new("couldn't read the settings"))?;
        if let Some(remote) = input.remote {
            settings.remote = remote;
        }
        if let Some(local) = input.local_detection {
            settings.local_detection = local;
        }
        for (days, field) in [
            (input.refresh_found_days, &mut settings.refresh_found_days),
            (
                input.refresh_unknown_days,
                &mut settings.refresh_unknown_days,
            ),
        ] {
            if let Some(days) = days {
                if !(1..=365).contains(&days) {
                    return Err(async_graphql::Error::new(
                        "refresh intervals are between 1 and 365 days",
                    ));
                }
                *field = days;
            }
        }
        settings.save(storage.as_ref()).await.map_err(|e| {
            tracing::warn!(error = %e, "saving segment settings failed");
            async_graphql::Error::new("couldn't save the settings")
        })?;
        if let Some(handle) = ctx.data_opt::<SegmentProvidersHandle>() {
            handle.wake.notify_one();
        }
        if let Some(SegmentDetection(wake)) = ctx.data_opt::<SegmentDetection>() {
            wake.notify_one();
        }
        Ok(settings)
    }

    /// Ask marker providers about `editionId` again now, in the background;
    /// what it shows stays until an answer replaces it. Admin only.
    async fn fetch_edition_segments(
        &self,
        ctx: &Context<'_>,
        edition_id: EditionId,
    ) -> async_graphql::Result<Edition> {
        access::require_admin(ctx)?;
        let storage = storage(ctx)?.clone();
        let edition = edition(&storage, edition_id).await?;
        let handle = ctx
            .data_opt::<SegmentProvidersHandle>()
            .ok_or_else(|| async_graphql::Error::new("no marker providers are set up"))?
            .clone();
        tokio::spawn(async move {
            let settings = SegmentSettings::load(storage.as_ref())
                .await
                .unwrap_or_default();
            if let Err(error) = handle.providers.fetch(edition_id, &settings).await {
                tracing::warn!(edition = %edition_id, %error, "fetching segments failed");
            }
        });
        Ok(edition)
    }

    /// Ask marker providers about every film and episode again, starting
    /// now. Returns how many editions are due. Admin only.
    async fn refetch_all_segments(&self, ctx: &Context<'_>) -> async_graphql::Result<u64> {
        access::require_admin(ctx)?;
        let reset = storage(ctx)?.reset_segment_fetches().await.map_err(|e| {
            tracing::warn!(error = %e, "resetting segment fetches failed");
            async_graphql::Error::new("couldn't start asking again")
        })?;
        if let Some(handle) = ctx.data_opt::<SegmentProvidersHandle>() {
            handle.wake.notify_one();
        }
        Ok(reset)
    }
}

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

/// `edition_id`'s chapters now, and again whenever they change: an
/// administrator's edit, a scan or a metadata match of its work. It ends once
/// the edition is gone or the caller can no longer see it.
pub(crate) async fn chapters_stream(
    ctx: &Context<'_>,
    edition_id: EditionId,
) -> async_graphql::Result<Pin<Box<dyn Stream<Item = Vec<Chapter>> + Send + 'static>>> {
    let user = access::request_user(ctx)?;
    let storage = storage(ctx)?.clone();
    if !access::can_edition(&storage, user, edition_id).await? {
        return Err(async_graphql::Error::new("edition not found"));
    }
    let first = edition(&storage, edition_id).await?;
    let work = first.work_id;
    let events = ctx
        .data_opt::<Arc<DomainEventBus>>()
        .map(|bus| bus.subscribe());
    Ok(Box::pin(async_stream::stream! {
        let mut last = first.chapters;
        yield last.clone();
        let Some(mut events) = events else { return };
        loop {
            let touched = match events.recv().await {
                Ok(DomainEvent::WorkMetadataChanged { work: changed, .. }) => changed == work,
                Ok(DomainEvent::ScanCompleted { updated_works, .. }) => updated_works.contains(&work),
                Ok(_) => false,
                // What was missed may have been this edition's.
                Err(RecvError::Lagged(_)) => true,
                Err(RecvError::Closed) => break,
            };
            if !touched {
                continue;
            }
            if !access::can_edition(&storage, user, edition_id).await.unwrap_or(false) {
                break;
            }
            match storage.get_edition(edition_id).await {
                Ok(Some(now)) if now.chapters != last => {
                    last = now.chapters;
                    yield last.clone();
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(e) => tracing::warn!(edition = %edition_id, error = %e, "reading chapters failed"),
            }
        }
    }))
}

async fn edition(storage: &Arc<dyn Storage>, id: EditionId) -> async_graphql::Result<Edition> {
    storage
        .get_edition(id)
        .await
        .map_err(|e| {
            tracing::warn!(edition = %id, error = %e, "edition lookup failed");
            async_graphql::Error::new("couldn't read the edition")
        })?
        .ok_or_else(|| async_graphql::Error::new("edition not found"))
}
