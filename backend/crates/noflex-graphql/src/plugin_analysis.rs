// SPDX-License-Identifier: AGPL-3.0-only

use std::{sync::Arc, time::Duration};

use async_graphql::{Context, Error, ErrorExtensions as _, ID, InputObject, Object, Result};
use futures::stream::BoxStream;
use noflex_core::{EditionId, MediaFileId, UserId, WorkId};
use noflex_plugin_host::{
    PluginRegistry,
    analysis::{AnalysisError, AnalysisService, AnalysisView},
};
use noflex_storage::plugin_analysis::{AnalysisJobId, AnalysisSpan, AnalysisTarget};
use tokio::sync::broadcast::error::RecvError;

use crate::{
    access,
    error::{ClientError, gql_err},
};

/// A half-open file-relative interval in milliseconds.
#[derive(InputObject)]
pub struct MediaAnalysisSpanInput {
    start_ms: u64,
    end_ms: u64,
}

/// The exact file, track, and interval to analyze. The host checks the work,
/// edition, and media file belong together and are visible to the caller.
#[derive(InputObject)]
pub struct MediaAnalysisTargetInput {
    work: WorkId,
    edition: EditionId,
    file: MediaFileId,
    /// Source stream index, not its position among audio tracks.
    track: Option<u32>,
    /// Omit for the full file.
    interval: Option<MediaAnalysisSpanInput>,
}

impl From<MediaAnalysisTargetInput> for AnalysisTarget {
    fn from(target: MediaAnalysisTargetInput) -> Self {
        Self {
            work: target.work,
            edition: target.edition,
            file: target.file,
            track: target.track,
            interval: target.interval.map(|span| AnalysisSpan {
                start_ms: span.start_ms,
                end_ms: span.end_ms,
            }),
        }
    }
}

impl ClientError for AnalysisError {
    fn into_client_error(self) -> Error {
        let (message, code) = match self {
            Self::Denied => ("analysis job or source not found", "NOT_FOUND"),
            Self::Invalid => ("invalid analysis request", "BAD_INPUT"),
            Self::Unavailable => ("analysis unavailable", "ANALYSIS_UNAVAILABLE"),
            Self::Limit => ("analysis capacity reached", "ANALYSIS_LIMIT"),
        };
        Error::new(message).extend_with(|_, ext| ext.set("code", code))
    }
}

fn caller(ctx: &Context<'_>) -> Result<(Arc<AnalysisService>, UserId)> {
    let user = access::user(ctx)?;
    let service = ctx
        .data::<Arc<PluginRegistry>>()?
        .analysis()
        .cloned()
        .ok_or_else(|| gql_err(AnalysisError::Unavailable))?;
    Ok((service, user))
}

fn parse_id(id: ID) -> Result<AnalysisJobId> {
    id.0.parse()
        .map(AnalysisJobId)
        .map_err(|_| gql_err(AnalysisError::Invalid))
}

/// Query root fields for the caller's own media analysis jobs.
#[derive(Default)]
pub struct PluginAnalysisQuery;

#[Object]
impl PluginAnalysisQuery {
    /// Read progress and any current, attributed result for the caller's job.
    async fn media_analysis_job(&self, ctx: &Context<'_>, id: ID) -> Result<AnalysisView> {
        let (service, user) = caller(ctx)?;
        service.user_job(user, parse_id(id)?).await.map_err(gql_err)
    }
}

/// Mutation root fields for the caller's own media analysis jobs.
#[derive(Default)]
pub struct PluginAnalysisMutation;

#[Object]
impl PluginAnalysisMutation {
    /// Queue analysis with an explicitly allowed provider, or reuse the
    /// caller's job if the source and implementation are still current.
    /// `version` is an extension contract's, and required for one; a core
    /// `noflex/…` contract has none.
    async fn request_media_analysis(
        &self,
        ctx: &Context<'_>,
        target: MediaAnalysisTargetInput,
        provider: String,
        contract: String,
        version: Option<u16>,
    ) -> Result<ID> {
        let (service, user) = caller(ctx)?;
        let id = service
            .submit_user(
                user,
                target.into(),
                &provider,
                &contract,
                version.unwrap_or(0),
            )
            .await
            .map_err(gql_err)?;
        Ok(ID(id.0.to_string()))
    }

    /// Cancel a queued or running job and return the resulting view.
    async fn cancel_media_analysis(&self, ctx: &Context<'_>, id: ID) -> Result<AnalysisView> {
        let (service, user) = caller(ctx)?;
        let id = parse_id(id)?;
        service.cancel_user(user, id).await.map_err(gql_err)?;
        service.user_job(user, id).await.map_err(gql_err)
    }
}

/// A user's analysis updates, with access checked on each read.
pub(crate) type AnalysisChanges = BoxStream<'static, Result<AnalysisView>>;

/// How soon a read that failed for a passing reason is tried again.
const REREAD: Duration = Duration::from_secs(2);

/// Read once, then reread the job after its committed changes. A read that
/// fails for a passing reason (the store busy) is retried rather than ending
/// the stream, so the client still sees the job finish; only losing access
/// to the job ends it.
pub(crate) async fn subscribe(ctx: &Context<'_>, id: ID) -> Result<AnalysisChanges> {
    let (service, user) = caller(ctx)?;
    let id = parse_id(id)?;
    let mut changes = service.subscribe_jobs();
    let initial = service.user_job(user, id).await.map_err(gql_err)?;
    Ok(Box::pin(async_stream::stream! {
        let mut last = initial;
        let mut reread_at = None;
        yield Ok(last.clone());
        loop {
            let changed = match reread_at {
                Some(at) => tokio::time::timeout_at(at, changes.recv())
                    .await
                    .unwrap_or(Ok(id)),
                None => changes.recv().await,
            };
            match changed {
                Ok(updated) if updated != id => continue,
                Err(RecvError::Closed) => break,
                Ok(_) | Err(RecvError::Lagged(_)) => {}
            }
            match service.user_job(user, id).await {
                Ok(next) => {
                    reread_at = None;
                    if next != last {
                        last = next;
                        yield Ok(last.clone());
                    }
                }
                Err(AnalysisError::Unavailable | AnalysisError::Limit) => {
                    reread_at = Some(tokio::time::Instant::now() + REREAD);
                }
                Err(error) => {
                    yield Err(gql_err(error));
                    break;
                }
            }
        }
    }))
}
