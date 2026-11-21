// SPDX-License-Identifier: AGPL-3.0-only
//
// An administrator's corrections to an edition's recap, intro, credits and
// preview, and asking for them to be detected again.

use std::sync::Arc;

use async_graphql::{Context, InputObject, Object};
use noflex_core::{EditionId, Segment, SegmentKind, SegmentSource};
use noflex_storage::{Storage, StorageError, domain::Edition};
use tokio::sync::Notify;

use crate::access;

/// Wakes the server's segment detection. Absent where nothing detects, as in
/// tests; asking to detect again then only forgets what was printed.
#[derive(Clone)]
pub struct SegmentDetection(pub Arc<Notify>);

/// A segment an administrator marks by hand.
#[derive(InputObject)]
struct SegmentInput {
    kind: SegmentKind,
    start_ms: i64,
    /// Exclusive; at most the edition's runtime.
    end_ms: i64,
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

fn storage<'a>(ctx: &'a Context<'a>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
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
