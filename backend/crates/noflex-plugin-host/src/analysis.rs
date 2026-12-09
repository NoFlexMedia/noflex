// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, RwLock, Weak,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use async_trait::async_trait;
use noflex_core::{EditionId, LibraryId, MediaFileId, UserId, WorkId, turns::Turns};
use noflex_storage::{
    Storage, StorageError,
    canonical::media_source_fingerprint,
    plugin_analysis::{
        AnalysisInput, AnalysisJob, AnalysisJobId, AnalysisOwner, AnalysisRevision,
        AnalysisSourceKind, AnalysisSpan, AnalysisState, AnalysisTarget, AnalysisValue, Loudness,
    },
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tokio::{
    sync::{Notify, Semaphore, broadcast},
    task::JoinHandle,
};
use uuid::Uuid;
use wasmtime::component::{Accessor, Component, HasSelf, Linker, Resource};

use crate::{
    BackgroundStep, BackgroundTaskHandle, HookKind, HostError, LoadedPlugin, PluginCtx, PluginId,
    PluginManifest, PressureHandle,
    dispatch::{CallTable, current_principal, has_capability},
    media::{
        AudioFormat, Container, ImageRequest, MediaError, MediaInfo, MediaRevision, StreamKind,
        Transform,
    },
    pressure::Resource as PressureResource,
};

mod bindings {
    wasmtime::component::bindgen!({
        inline: "
            package noflex:analysis-host;
            world analysis {
                import noflex:plugin/analysis-source@0.1.0;
                import noflex:plugin/host-analysis@0.1.0;
                export noflex:plugin/analysis-provider@0.1.0;
            }
        ",
        path: "../noflex-plugin-wit/wit",
        world: "noflex:analysis-host/analysis",
        imports: { default: trappable },
        with: {
            "noflex:plugin/analysis-source.source": crate::analysis::ScopedSource,
            "noflex:plugin/media-types": crate::media::bindings::noflex::plugin::media_types,
        },
    });
}
pub(crate) use bindings::Analysis as AnalysisPlugin;
use bindings::{
    AnalysisPre,
    exports::noflex::plugin::analysis_provider as provider,
    noflex::plugin::{analysis_source, analysis_types as types, host_analysis as wit},
};

/// The core loudness contract, typed as the WIT `loudness` record.
pub const LOUDNESS: &str = "noflex/loudness";
const MAX_STATE_BYTES: usize = 16 * 1024;
const AUDIO_MS: u32 = 10_000;
/// Ten seconds of 48 kHz stereo f32 is 3.84 MB.
const AUDIO_BYTES: u32 = 4 * 1024 * 1024;
const AUDIO_READS: u32 = 8;
const PIXEL_READS: u32 = 8;
const PIXEL_BYTES: u32 = 8 * 1024 * 1024;
const MAX_TARGET_MS: u64 = 24 * 60 * 60 * 1_000;
const FRESHNESS: time::Duration = time::Duration::hours(1);
/// The first retry of a step that couldn't run; each after waits twice as
/// long, up to [`FRESHNESS`].
const RETRY: time::Duration = time::Duration::minutes(1);
/// Steps in a row that couldn't run before a job fails: about two hours of
/// backing off.
const ATTEMPTS: u32 = 8;
const POLL: Duration = Duration::from_secs(2);
const CALL_BUDGET: Duration = Duration::from_secs(60);

/// One analyzer claim, with its algorithm or model revision.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisClaim {
    pub contract: String,
    /// An extension contract's version; a core `noflex/…` contract omits it (0).
    #[serde(default)]
    pub version: u16,
    pub model: String,
    /// The only decoded source kind this contract receives. Defaults to audio.
    #[serde(default)]
    pub source: AnalysisSourceKind,
}

/// Operator grants for analysis providers, by plugin ID and exact library ID.
pub type AnalysisGrants = HashMap<String, Vec<LibraryId>>;

/// Current progress in a durable analysis job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, async_graphql::Enum)]
#[graphql(name = "MediaAnalysisPhase")]
pub enum AnalysisPhase {
    Queued,
    Complete,
    Failed,
    Cancelled,
}

/// The client-safe view, without checkpoints, paths, or provider diagnostics.
#[derive(Debug, Clone, PartialEq, async_graphql::SimpleObject)]
#[graphql(name = "MediaAnalysisJob")]
pub struct AnalysisView {
    pub phase: AnalysisPhase,
    pub through_ms: u64,
    pub result: Option<AnalysisResult>,
}

/// A result attributed to the exact track and interval read. Only core
/// contracts' results are shown, and those carry no version of their own.
#[derive(Debug, Clone, PartialEq, async_graphql::SimpleObject)]
#[graphql(name = "MediaAnalysisResult")]
pub struct AnalysisResult {
    pub target: AnalysisTarget,
    pub provider: String,
    pub contract: String,
    pub implementation: String,
    pub model: String,
    pub source_revision: String,
    pub value: AnalysisResultValue,
}

/// A core contract's typed value. An extension contract's value is opaque
/// bytes for its submitting plugin alone, so clients never see one.
#[derive(Debug, Clone, PartialEq, async_graphql::Union)]
#[graphql(name = "MediaAnalysisValue")]
pub enum AnalysisResultValue {
    Loudness(Loudness),
}

/// Confined analysis input. Implementations enforce current user access when
/// `user` is present, and never use a different library or expose personal Photos.
/// The host calls these only after matching the provider's operator grant.
#[async_trait]
pub trait AnalysisMedia: Send + Sync {
    /// Describe a current, authorized byte source.
    async fn info(
        &self,
        user: Option<UserId>,
        library: LibraryId,
        file: MediaFileId,
    ) -> Result<MediaInfo, MediaError>;

    /// Decode only the requested range of the already authorized byte revision.
    async fn transform(
        &self,
        user: Option<UserId>,
        library: LibraryId,
        file: MediaFileId,
        revision: MediaRevision,
        request: Transform,
    ) -> Result<Vec<u8>, MediaError>;

    /// Decode `span` of the authorized revision's audio for `job`, which may
    /// carry on the decode its previous read left off where `span` starts.
    /// Fewer bytes than [`AudioSpan::byte_len`] mean the track ended there.
    async fn audio(
        &self,
        user: Option<UserId>,
        library: LibraryId,
        file: MediaFileId,
        revision: MediaRevision,
        job: AnalysisJobId,
        span: AudioSpan,
    ) -> Result<Vec<u8>, MediaError>;

    /// Stop whatever decode `job` kept running; it reads no more.
    fn release(&self, job: AnalysisJobId);
}

/// A span of one audio track, as an analysis job reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSpan {
    pub start_ms: u64,
    pub end_ms: u64,
    /// Ordinal among the file's audio tracks.
    pub track: u32,
    pub format: AudioFormat,
}

impl AudioSpan {
    /// The bytes the span holds: whole frames, counted from the timeline's
    /// start so back-to-back spans add up exactly.
    pub fn byte_len(&self) -> usize {
        let frames = self.format.frames_at(self.end_ms) - self.format.frames_at(self.start_ms);
        frames as usize * self.format.frame_bytes()
    }
}

/// Safe failure returned to an analysis client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AnalysisError {
    #[error("analysis access denied")]
    Denied,
    #[error("invalid analysis request")]
    Invalid,
    #[error("analysis unavailable")]
    Unavailable,
    #[error("analysis capacity reached")]
    Limit,
}

impl From<StorageError> for AnalysisError {
    fn from(error: StorageError) -> Self {
        match error {
            StorageError::Constraint(_) => Self::Limit,
            _ => Self::Unavailable,
        }
    }
}

impl From<MediaError> for AnalysisError {
    fn from(error: MediaError) -> Self {
        match error {
            MediaError::Denied => Self::Denied,
            MediaError::Stale | MediaError::Unavailable | MediaError::Expired => Self::Unavailable,
            MediaError::BadInput => Self::Invalid,
        }
    }
}

impl From<AnalysisError> for types::AnalysisError {
    fn from(error: AnalysisError) -> Self {
        match error {
            AnalysisError::Denied => Self::Denied,
            AnalysisError::Invalid => Self::Invalid,
            AnalysisError::Unavailable => Self::Unavailable,
            AnalysisError::Limit => Self::Limit,
        }
    }
}

/// A core `noflex/…` contract is typed in the WIT, so the API version covers
/// it and it carries version 0; an extension contract's opaque bytes carry
/// their own nonzero version.
fn valid_contract(name: &str, version: u16) -> bool {
    name.len() <= 96
        && name.split_once('/').is_some_and(|(owner, name)| {
            [owner, name].into_iter().all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            }) && if owner == "noflex" {
                name == "loudness" && version == 0
            } else {
                version != 0
            }
        })
}

/// Reject ambiguous claims and reserve core contract names for typed results.
pub(crate) fn check_manifest(manifest: &PluginManifest) -> Result<(), String> {
    let hook = manifest
        .hooks
        .iter()
        .any(|name| name == "analysis-provider");
    if hook == manifest.analysis.is_empty() || manifest.analysis.len() > 16 {
        return Err("analysis-provider requires one to sixteen [[analysis]] claims".into());
    }
    let mut seen = HashSet::new();
    for claim in &manifest.analysis {
        if !valid_contract(&claim.contract, claim.version)
            || (claim.contract == LOUDNESS && claim.source != AnalysisSourceKind::Audio)
            || claim.model.trim().is_empty()
            || claim.model.len() > 128
            || claim.model.chars().any(char::is_control)
            || !seen.insert((&claim.contract, claim.version))
        {
            return Err("invalid or repeated analysis provider contract".into());
        }
    }
    Ok(())
}

/// Check the component exports the analysis provider it claims.
pub(crate) fn validate_component(
    component: &Component,
    linker: &Linker<PluginCtx>,
    id: &PluginId,
) -> Result<(), HostError> {
    let pre = linker
        .instantiate_pre(component)
        .map_err(|e| HostError::Wasm(format!("linking analysis provider {id}: {e}")))?;
    AnalysisPre::new(pre).map_err(|_| HostError::HookNotExported {
        id: id.0.clone(),
        hook: HookKind::AnalysisProvider.as_str(),
    })?;
    Ok(())
}

/// Link the request API and job-scoped source imports.
pub(crate) fn add_to_linker(linker: &mut Linker<PluginCtx>) -> wasmtime::Result<()> {
    analysis_source::add_to_linker::<_, HasSelf<PluginCtx>>(linker, |ctx| ctx)?;
    wit::add_to_linker::<_, HasSelf<PluginCtx>>(linker, |ctx| ctx)
}

type Plugins = RwLock<HashMap<PluginId, Arc<LoadedPlugin>>>;

/// Owns the server worker's lifetime so in-process restarts can't leave one behind.
pub struct AnalysisWorker(JoinHandle<()>);

impl Drop for AnalysisWorker {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Durable queue for media analysis; guest execution stays on the provider's
/// normal instance and waits at the same pressure gate as native sweeps.
pub struct AnalysisService {
    storage: Arc<dyn Storage>,
    media: Arc<dyn AnalysisMedia>,
    grants: Arc<crate::PluginGrants>,
    plugins: Weak<Plugins>,
    wake: Notify,
    changes: broadcast::Sender<AnalysisJobId>,
}

impl AnalysisService {
    /// Make the service share the registry's live generations without owning them.
    pub(crate) fn new(
        storage: Arc<dyn Storage>,
        media: Arc<dyn AnalysisMedia>,
        grants: Arc<crate::PluginGrants>,
        plugins: &Arc<Plugins>,
    ) -> Self {
        Self {
            storage,
            media,
            grants,
            plugins: Arc::downgrade(plugins),
            wake: Notify::new(),
            changes: broadcast::channel(64).0,
        }
    }

    /// Subscribe to committed job IDs. Receivers must authorize through
    /// [`Self::user_job`] before disclosing even an ID to a client.
    pub fn subscribe_jobs(&self) -> broadcast::Receiver<AnalysisJobId> {
        self.changes.subscribe()
    }

    /// Queue one explicitly operator-granted source with no user principal.
    /// There is no equivalent guest import and no access to other files in the job.
    /// `version` is 0 for a core `noflex/…` contract, an extension's otherwise.
    pub async fn submit_service(
        &self,
        target: AnalysisTarget,
        provider: &str,
        contract: &str,
        version: u16,
    ) -> Result<AnalysisJobId, AnalysisError> {
        self.submit(
            AnalysisOwner {
                user: None,
                caller: String::new(),
            },
            target,
            provider,
            contract,
            version,
            None,
        )
        .await
    }

    /// Submit or reuse a job owned by the authenticated client user; `version`
    /// as for [`Self::submit_service`].
    pub async fn submit_user(
        &self,
        user: UserId,
        target: AnalysisTarget,
        provider: &str,
        contract: &str,
        version: u16,
    ) -> Result<AnalysisJobId, AnalysisError> {
        self.submit(
            AnalysisOwner {
                user: Some(user),
                caller: String::new(),
            },
            target,
            provider,
            contract,
            version,
            None,
        )
        .await
    }

    /// Read the authenticated user's current progress and any safe result.
    pub async fn user_job(
        self: &Arc<Self>,
        user: UserId,
        id: AnalysisJobId,
    ) -> Result<AnalysisView, AnalysisError> {
        Caller::user(self, user).view(id).await
    }

    /// Cancel only an unfinished job owned by the authenticated client user.
    pub async fn cancel_user(
        self: &Arc<Self>,
        user: UserId,
        id: AnalysisJobId,
    ) -> Result<bool, AnalysisError> {
        Caller::user(self, user).cancel(id).await
    }

    async fn submit(
        &self,
        owner: AnalysisOwner,
        target: AnalysisTarget,
        provider: &str,
        contract: &str,
        version: u16,
        activation: Option<&crate::activation::Activation>,
    ) -> Result<AnalysisJobId, AnalysisError> {
        if !valid_contract(contract, version) || provider.len() > 64 {
            return Err(AnalysisError::Invalid);
        }
        let key = serde_json::to_vec(&(&owner, &target, provider, contract, version))
            .map_err(|_| AnalysisError::Invalid)?;
        let mut id = [0; 16];
        id.copy_from_slice(&Sha256::digest(key)[..16]);
        let id = AnalysisJobId(Uuid::from_bytes(id));
        let mut prior = self.storage.analysis_job(id).await?;
        let (input, plugin) = self
            .resolve(&owner, &target, provider, contract, version)
            .await?;
        for _ in 0..3 {
            let expected = prior.as_ref().map(|job| job.revision);
            let mut job = prior.take().unwrap_or_else(|| AnalysisJob {
                id,
                revision: AnalysisRevision::default(),
                owner: owner.clone(),
                target: target.clone(),
                provider: provider.into(),
                contract: contract.into(),
                version,
                input: input.clone(),
                state: AnalysisState::Cancelled,
                due_at: OffsetDateTime::now_utc(),
                attempts: 0,
            });
            if job.owner != owner
                || job.target != target
                || job.provider != provider
                || job.contract != contract
                || job.version != version
                || !plugin.analysis_live()
                || activation.is_some_and(|activation| !activation.is_live())
            {
                return Err(AnalysisError::Denied);
            }
            if job.input == input
                && matches!(
                    job.state,
                    AnalysisState::Queued { .. } | AnalysisState::Complete(_)
                )
            {
                return Ok(id);
            }
            job.restart(input.clone());
            if self.save(&mut job, expected, true).await? {
                return Ok(id);
            }
            prior = self.storage.analysis_job(id).await?;
        }
        Err(AnalysisError::Unavailable)
    }

    async fn resolve(
        &self,
        owner: &AnalysisOwner,
        target: &AnalysisTarget,
        provider: &str,
        contract: &str,
        version: u16,
    ) -> Result<(AnalysisInput, Arc<LoadedPlugin>), AnalysisError> {
        let grants = self.grants.current();
        let allowed = grants
            .analysis()
            .get(provider)
            .filter(|libs| !libs.is_empty())
            .ok_or(AnalysisError::Denied)?;
        let (work, media) = self.association(target).await?;
        if !allowed.contains(&work.library_id) {
            return Err(AnalysisError::Denied);
        }
        if let Some(user) = owner.user
            && !self
                .storage
                .accessible_work_ids(user, &[work.id])
                .await?
                .contains(&work.id)
        {
            return Err(AnalysisError::Denied);
        }
        let plugin = self
            .plugins
            .upgrade()
            .and_then(|plugins| {
                plugins
                    .read()
                    .ok()?
                    .get(&PluginId(provider.into()))
                    .cloned()
            })
            .filter(|plugin| plugin.analysis_live())
            .ok_or(AnalysisError::Unavailable)?;
        let claim = plugin
            .manifest
            .analysis
            .iter()
            .find(|claim| claim.contract == contract && claim.version == version)
            .ok_or(AnalysisError::Unavailable)?;
        let info = self
            .media
            .info(owner.user, work.library_id, target.file)
            .await?;
        let (current_work, current) = self.association(target).await?;
        if work.library_id != current_work.library_id
            || media.path != current.path
            || media.mtime != current.mtime
            || media.size_bytes != current.size_bytes
            || current.size_bytes != info.size_bytes
            || !plugin.analysis_live()
        {
            return Err(AnalysisError::Unavailable);
        }
        let selection = select_source(claim.source, &info, target)?;
        let implementation = format!("{}+{}", plugin.manifest.version, plugin.binary_sha256);
        let input = AnalysisInput {
            library: work.library_id,
            scan: media_source_fingerprint(&media.path, media.size_bytes, media.mtime),
            revision: hex::encode(info.revision.0),
            implementation,
            model: claim.model.clone(),
            source: claim.source,
            interval: selection.interval,
            track: selection.track,
            track_index: selection.index,
        };
        Ok((input, plugin))
    }

    async fn association(
        &self,
        target: &AnalysisTarget,
    ) -> Result<(noflex_storage::Work, noflex_storage::MediaFile), AnalysisError> {
        let work = self
            .storage
            .work_for_edition(target.edition)
            .await?
            .filter(|work| work.id == target.work && work.kind != noflex_core::WorkKind::Photo)
            .ok_or(AnalysisError::Denied)?;
        let file = self
            .storage
            .media_file_by_id(target.file)
            .await?
            .filter(|media| media.edition_id == target.edition)
            .ok_or(AnalysisError::Denied)?;
        Ok((work, file))
    }

    /// Write `job` over `expected`, checking its source unless `scan` is
    /// false and only its schedule changed, and give it the stored revision.
    async fn save(
        &self,
        job: &mut AnalysisJob,
        expected: Option<AnalysisRevision>,
        scan: bool,
    ) -> Result<bool, AnalysisError> {
        let revision = match expected {
            Some(expected) if !scan => self.storage.reschedule_analysis_job(job, expected).await?,
            _ => self.storage.put_analysis_job(job, expected).await?,
        };
        let Some(revision) = revision else {
            return Ok(false);
        };
        job.revision = revision;
        let _ = self.changes.send(job.id);
        if matches!(job.state, AnalysisState::Queued { .. }) {
            self.wake.notify_one();
        } else {
            // Finished, failed or cancelled: it reads no more audio.
            self.media.release(job.id);
        }
        Ok(true)
    }

    /// Run the one server worker. Aborting it leaves any unfinished step at its last checkpoint.
    /// Each step reads media, so it takes its turn with the server's other
    /// media sweeps (`turns`).
    pub fn spawn(
        self: Arc<Self>,
        pressure: PressureHandle,
        turns: Turns,
        task: BackgroundTaskHandle,
    ) -> AnalysisWorker {
        AnalysisWorker(tokio::spawn(async move {
            let mut gate = pressure.gate(&[PressureResource::Cpu, PressureResource::Disk]);
            let mut prune_at = Instant::now();
            let mut changes = self.grants.subscribe();
            loop {
                let enabled = changes
                    .borrow_and_update()
                    .analysis()
                    .values()
                    .any(|libraries| !libraries.is_empty());
                if Instant::now() >= prune_at {
                    prune_at = Instant::now() + Duration::from_secs(60 * 60);
                    if let Err(error) = self
                        .storage
                        .prune_analysis_jobs(OffsetDateTime::now_utc())
                        .await
                    {
                        tracing::warn!(%error, "analysis job expiry failed");
                    }
                }
                if !enabled {
                    tokio::select! {
                        () = tokio::time::sleep_until(tokio::time::Instant::from_std(prune_at)) => {},
                        _ = changes.changed() => {},
                    }
                    continue;
                }
                match self.storage.next_analysis_job().await {
                    Ok(Some(job)) => {
                        let run = task.start();
                        run.step(BackgroundStep::AnalysingMedia, Some(1));
                        let _turn = run.take_turn(&turns, &mut gate).await;
                        // A cancellation or fresh request could have superseded the job while it waited.
                        if self.is_current(&job).await {
                            match self.advance(job).await {
                                Ok(ok) => run.finished(ok),
                                Err(error) => {
                                    run.finished(false);
                                    tracing::warn!(%error, "analysis job update failed");
                                    tokio::time::sleep(POLL).await;
                                }
                            }
                        }
                        tokio::task::yield_now().await;
                        continue;
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!(%error, "analysis queue unavailable"),
                }
                tokio::select! {
                    _ = self.wake.notified() => {},
                    _ = tokio::time::sleep(POLL) => {},
                }
            }
        }))
    }

    async fn is_current(&self, job: &AnalysisJob) -> bool {
        self.storage
            .analysis_job(job.id)
            .await
            .is_ok_and(|current| current.is_some_and(|current| current.revision == job.revision))
    }

    async fn advance(self: &Arc<Self>, mut job: AnalysisJob) -> Result<bool, AnalysisError> {
        let expected = Some(job.revision);
        let (input, plugin) = match self
            .resolve(
                &job.owner,
                &job.target,
                &job.provider,
                &job.contract,
                job.version,
            )
            .await
        {
            Ok(resolved) => resolved,
            Err(_) => return self.retry(job).await,
        };
        if job.input != input {
            job.restart(input);
            return self.save(&mut job, expected, true).await;
        }
        let AnalysisState::Queued {
            through_ms,
            checkpoint,
        } = &job.state
        else {
            job.due_at = OffsetDateTime::now_utc() + FRESHNESS;
            return self.save(&mut job, expected, false).await;
        };
        let request = provider::Request {
            contract: job.contract.clone(),
            version: job.version,
            interval: job.input.interval.map_or(
                types::Span {
                    start_ms: 0,
                    end_ms: 0,
                },
                Into::into,
            ),
            through_ms: *through_ms,
            checkpoint: checkpoint.clone(),
        };
        let source = Arc::new(ScopedSource::new(
            self.clone(),
            job.clone(),
            Arc::downgrade(&plugin),
        ));
        let deadline = Instant::now() + CALL_BUDGET;
        let outcome = plugin
            .call_analysis(AnalysisCall {
                source,
                request,
                deadline,
            })
            .await;
        let current = self
            .resolve(
                &job.owner,
                &job.target,
                &job.provider,
                &job.contract,
                job.version,
            )
            .await;
        if !plugin.analysis_live()
            || current.as_ref().map(|(input, _)| input).ok() != Some(&job.input)
        {
            return self.retry(job).await;
        }
        let state = match outcome {
            Ok(Ok(outcome)) => validate_outcome(&job, *through_ms, outcome),
            // A provider that can't run now, or a step that ran out of time,
            // goes again from its last checkpoint.
            Ok(Err(types::AnalysisError::Unavailable))
            | Err(HostError::Overloaded { .. } | HostError::DeadlineExceeded { .. }) => {
                return self.retry(job).await;
            }
            _ => None,
        };
        let ok = state.is_some();
        job.state = state.unwrap_or(AnalysisState::Failed);
        job.attempts = 0;
        job.due_at = OffsetDateTime::now_utc()
            + if matches!(job.state, AnalysisState::Queued { .. }) {
                time::Duration::ZERO
            } else {
                FRESHNESS
            };
        let id = job.id;
        if !self.save(&mut job, expected, true).await? {
            return Ok(false);
        }
        tracing::info!(target: crate::audit::TARGET, event = "analysis_step", job = %id.0,
            provider = %plugin.id, ok);
        Ok(ok)
    }

    /// Put off a step that couldn't run. A queued job backs off and fails
    /// after [`ATTEMPTS`] in a row; a finished one keeps its freshness
    /// check, so a source that went away doesn't loop its finished jobs.
    async fn retry(&self, mut job: AnalysisJob) -> Result<bool, AnalysisError> {
        let expected = Some(job.revision);
        let now = OffsetDateTime::now_utc();
        if matches!(job.state, AnalysisState::Queued { .. }) {
            job.attempts += 1;
            if job.attempts >= ATTEMPTS {
                job.state = AnalysisState::Failed;
                job.due_at = now + FRESHNESS;
            } else {
                job.due_at = now + backoff(job.attempts);
            }
        } else {
            job.due_at = now + FRESHNESS;
        }
        self.save(&mut job, expected, false).await?;
        Ok(false)
    }
}

/// How long to wait after the `attempts`th step in a row that couldn't run.
fn backoff(attempts: u32) -> time::Duration {
    let doublings = attempts.saturating_sub(1).min(6);
    (RETRY * 2_i32.pow(doublings)).min(FRESHNESS)
}

#[derive(Debug, PartialEq, Eq)]
struct SourceSelection {
    track: Option<u32>,
    index: Option<u32>,
    interval: Option<AnalysisSpan>,
}

fn select_source(
    source: AnalysisSourceKind,
    info: &MediaInfo,
    target: &AnalysisTarget,
) -> Result<SourceSelection, AnalysisError> {
    let kind = match source {
        AnalysisSourceKind::Still => {
            if info.container.is_none() || target.track.is_some() || target.interval.is_some() {
                return Err(AnalysisError::Invalid);
            }
            return Ok(SourceSelection {
                track: None,
                index: None,
                interval: None,
            });
        }
        AnalysisSourceKind::Audio => StreamKind::Audio,
        AnalysisSourceKind::Video => StreamKind::Video,
    };
    if matches!(
        info.container,
        Some(Container::Jpeg | Container::Png | Container::Webp | Container::Gif)
    ) {
        return Err(AnalysisError::Invalid);
    }
    let duration = info
        .duration_ms
        .filter(|ms| (1..=MAX_TARGET_MS).contains(ms))
        .ok_or(AnalysisError::Invalid)?;
    let whole = AnalysisSpan {
        start_ms: 0,
        end_ms: duration,
    };
    let interval = target.interval.unwrap_or(whole);
    if interval.start_ms >= interval.end_ms
        || interval.end_ms > duration
        || (source == AnalysisSourceKind::Video && interval != whole)
    {
        return Err(AnalysisError::Invalid);
    }
    let stream = info
        .streams
        .iter()
        .find(|stream| {
            stream.kind == kind
                && stream.track.is_some()
                && (kind != StreamKind::Audio || stream.index.is_some())
                && target.track.is_none_or(|track| stream.index == Some(track))
        })
        .ok_or(AnalysisError::Invalid)?;
    Ok(SourceSelection {
        track: stream.track,
        index: stream.index,
        interval: Some(interval),
    })
}

fn validate_outcome(
    job: &AnalysisJob,
    through: u64,
    outcome: provider::Outcome,
) -> Option<AnalysisState> {
    match outcome {
        provider::Outcome::More(next)
            if next.through_ms.saturating_sub(through) >= 1_000
                && job
                    .input
                    .interval
                    .is_some_and(|span| next.through_ms < span.end_ms)
                && next.state.len() <= MAX_STATE_BYTES =>
        {
            Some(AnalysisState::Queued {
                through_ms: next.through_ms,
                checkpoint: next.state,
            })
        }
        provider::Outcome::Complete(types::Payload::Loudness(measured))
            if job.contract == LOUDNESS =>
        {
            let interval = job.input.interval?;
            let measured = Loudness::from(measured);
            measured
                .is_plausible(interval.end_ms - interval.start_ms)
                .then_some(AnalysisState::Complete(AnalysisValue::Loudness(measured)))
        }
        provider::Outcome::Complete(types::Payload::Opaque(bytes))
            if job.contract != LOUDNESS && bytes.len() <= MAX_STATE_BYTES =>
        {
            Some(AnalysisState::Complete(AnalysisValue::Opaque(bytes)))
        }
        _ => None,
    }
}

impl From<types::Loudness> for Loudness {
    fn from(measured: types::Loudness) -> Self {
        Self {
            integrated_lufs: measured.integrated_lufs,
            true_peak_dbtp: measured.true_peak_dbtp,
            sample_peak_dbfs: measured.sample_peak_dbfs,
            range_lu: measured.range_lu,
            duration_ms: measured.duration_ms,
            blocks: measured.blocks,
            histogram: measured.histogram,
            lead_silence_ms: measured.lead_silence_ms,
            trail_silence_ms: measured.trail_silence_ms,
            intro: measured.intro,
            outro: measured.outro,
        }
    }
}

impl From<Loudness> for types::Loudness {
    fn from(measured: Loudness) -> Self {
        Self {
            integrated_lufs: measured.integrated_lufs,
            true_peak_dbtp: measured.true_peak_dbtp,
            sample_peak_dbfs: measured.sample_peak_dbfs,
            range_lu: measured.range_lu,
            duration_ms: measured.duration_ms,
            blocks: measured.blocks,
            histogram: measured.histogram,
            lead_silence_ms: measured.lead_silence_ms,
            trail_silence_ms: measured.trail_silence_ms,
            intro: measured.intro,
            outro: measured.outro,
        }
    }
}

/// The source is borrowed by the exact component task group that received it.
pub struct ScopedSource {
    service: Arc<AnalysisService>,
    job: AnalysisJob,
    plugin: Weak<LoadedPlugin>,
    audio_ms: AtomicU32,
    audio_bytes: AtomicU32,
    audio_reads: AtomicU32,
    pixel_bytes: AtomicU32,
    pixel_reads: AtomicU32,
    slot: Semaphore,
    live: AtomicBool,
}

impl ScopedSource {
    /// A source for one analyze invocation, with its full read budgets.
    fn new(service: Arc<AnalysisService>, job: AnalysisJob, plugin: Weak<LoadedPlugin>) -> Self {
        Self {
            service,
            job,
            plugin,
            audio_ms: AtomicU32::new(AUDIO_MS),
            audio_bytes: AtomicU32::new(AUDIO_BYTES),
            audio_reads: AtomicU32::new(AUDIO_READS),
            pixel_bytes: AtomicU32::new(PIXEL_BYTES),
            pixel_reads: AtomicU32::new(PIXEL_READS),
            slot: Semaphore::new(1),
            live: AtomicBool::new(true),
        }
    }

    /// Revoke the source when its export returns, even if an import still holds it.
    pub(crate) fn retire(&self) {
        self.live.store(false, Ordering::Release);
    }

    fn is_live(&self) -> bool {
        self.live.load(Ordering::Acquire)
            && self
                .plugin
                .upgrade()
                .is_some_and(|plugin| plugin.analysis_live())
    }

    async fn check(&self) -> Result<(), AnalysisError> {
        if !self.is_live() {
            return Err(AnalysisError::Denied);
        }
        let (work, media) = self.service.association(&self.job.target).await?;
        if work.library_id != self.job.input.library
            || media_source_fingerprint(&media.path, media.size_bytes, media.mtime)
                != self.job.input.scan
            || !self.service.is_current(&self.job).await
            || !self.is_live()
        {
            return Err(AnalysisError::Denied);
        }
        Ok(())
    }

    fn require_kind(&self, kind: AnalysisSourceKind) -> Result<&AnalysisInput, AnalysisError> {
        (self.job.input.source == kind)
            .then_some(&self.job.input)
            .ok_or(AnalysisError::Denied)
    }

    /// Run `read` on the job's source revision, failing as soon as the job
    /// stops being current.
    async fn decode<F>(
        &self,
        read: impl FnOnce(MediaRevision) -> F,
    ) -> Result<Vec<u8>, AnalysisError>
    where
        F: Future<Output = Result<Vec<u8>, MediaError>>,
    {
        let mut revision = [0; 32];
        hex::decode_to_slice(&self.job.input.revision, &mut revision)
            .map_err(|_| AnalysisError::Unavailable)?;
        let mut changes = self.service.subscribe_jobs();
        self.check().await?;
        let decode = read(MediaRevision(revision));
        tokio::pin!(decode);
        let bytes = loop {
            tokio::select! {
                biased;
                bytes = &mut decode => break bytes?,
                change = changes.recv() => match change {
                    Ok(id) if id == self.job.id => self.check().await?,
                    Err(broadcast::error::RecvError::Lagged(_)) => self.check().await?,
                    _ => {},
                }
            }
        };
        self.check().await?;
        Ok(bytes)
    }

    async fn transform(&self, request: Transform) -> Result<Vec<u8>, AnalysisError> {
        let input = &self.job.input;
        self.decode(|revision| {
            self.service.media.transform(
                self.job.owner.user,
                input.library,
                self.job.target.file,
                revision,
                request,
            )
        })
        .await
    }

    async fn audio(
        &self,
        span: types::Span,
        format: AudioFormat,
    ) -> Result<Vec<u8>, AnalysisError> {
        let input = self.require_kind(AnalysisSourceKind::Audio)?;
        let interval = input.interval.ok_or(AnalysisError::Denied)?;
        let track = input.track.ok_or(AnalysisError::Denied)?;
        let format = format.check()?;
        let duration = span
            .end_ms
            .checked_sub(span.start_ms)
            .filter(|len| (1..=u64::from(AUDIO_MS)).contains(len))
            .ok_or(AnalysisError::Invalid)?;
        if span.start_ms < interval.start_ms || span.end_ms > interval.end_ms {
            return Err(AnalysisError::Denied);
        }
        let span = AudioSpan {
            start_ms: span.start_ms,
            end_ms: span.end_ms,
            track,
            format,
        };
        let max = span.byte_len();
        let _permit = self.slot.try_acquire().map_err(|_| AnalysisError::Limit)?;
        charge(&self.audio_reads, 1)?;
        charge(&self.audio_ms, duration as u32)?;
        charge(&self.audio_bytes, max as u32)?;
        let bytes = self
            .decode(|revision| {
                self.service.media.audio(
                    self.job.owner.user,
                    input.library,
                    self.job.target.file,
                    revision,
                    self.job.id,
                    span,
                )
            })
            .await?;
        if bytes.len() > max || !bytes.len().is_multiple_of(format.frame_bytes()) {
            return Err(AnalysisError::Unavailable);
        }
        // Short is the end of the track, which can come before the
        // container's duration says.
        Ok(bytes)
    }

    async fn frame(
        &self,
        timestamp_ms: u64,
        image: ImageRequest,
    ) -> Result<Vec<u8>, AnalysisError> {
        let input = self.require_kind(AnalysisSourceKind::Video)?;
        let interval = input.interval.ok_or(AnalysisError::Denied)?;
        if !(interval.start_ms..interval.end_ms).contains(&timestamp_ms) {
            return Err(AnalysisError::Denied);
        }
        let track = input.track.ok_or(AnalysisError::Denied)?;
        self.pixels(Transform::Video {
            timestamp_ms,
            track,
            image,
        })
        .await
    }

    async fn image(&self, request: ImageRequest) -> Result<Vec<u8>, AnalysisError> {
        self.require_kind(AnalysisSourceKind::Still)?;
        self.pixels(Transform::Image(request)).await
    }

    async fn pixels(&self, request: Transform) -> Result<Vec<u8>, AnalysisError> {
        let max = request.output_limit()?;
        let _permit = self.slot.try_acquire().map_err(|_| AnalysisError::Limit)?;
        charge(&self.pixel_reads, 1)?;
        charge(&self.pixel_bytes, max as u32)?;
        let bytes = self.transform(request).await?;
        if bytes.len() != max {
            return Err(AnalysisError::Unavailable);
        }
        Ok(bytes)
    }
}

fn charge(budget: &AtomicU32, amount: u32) -> Result<(), AnalysisError> {
    budget
        .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
            left.checked_sub(amount)
        })
        .map(|_| ())
        .map_err(|_| AnalysisError::Limit)
}

/// A queued call, with one input and an absolute deadline including queue time.
pub(crate) struct AnalysisCall {
    source: Arc<ScopedSource>,
    request: provider::Request,
    pub(crate) deadline: Instant,
}

/// An application failure does not trap or recycle the provider's store.
pub(crate) type AnalysisOutcome =
    Result<Result<provider::Outcome, types::AnalysisError>, HostError>;

/// Run one provider step with a borrowed, call-local input and no ambient user.
pub(crate) async fn call(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: Instant,
    plugin: &AnalysisPlugin,
    work: AnalysisCall,
) -> AnalysisOutcome {
    if work.source.check().await.is_err() {
        return Ok(Err(types::AnalysisError::Denied));
    }
    let func = plugin.noflex_plugin_analysis_provider().func_analyze();
    let (call, _registration) = accessor
        .with(|mut access| {
            let call =
                func.start_call_concurrent(&mut access, (Resource::new_borrow(0), work.request))?;
            let registration = calls.register_analysis(call.group(), deadline, work.source);
            Ok::<_, wasmtime::Error>((call, registration))
        })
        .map_err(|e| HostError::Wasm(format!("start analysis: {e}")))?;
    let (response,) = func
        .finish_call_concurrent(accessor, call)
        .await
        .map_err(|e| HostError::Wasm(format!("finish analysis: {e}")))?;
    Ok(response)
}

impl analysis_source::Host for PluginCtx {}

impl analysis_source::HostSource for PluginCtx {
    fn drop(&mut self, _: Resource<ScopedSource>) -> wasmtime::Result<()> {
        Ok(())
    }
}

impl analysis_source::HostSourceWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn audio(
        accessor: &Accessor<PluginCtx, Self>,
        source: Resource<ScopedSource>,
        span: types::Span,
        format: analysis_source::AudioFormat,
    ) -> wasmtime::Result<Result<Vec<u8>, types::AnalysisError>> {
        let result = match scoped_source(accessor, source) {
            Ok(source) => source.audio(span, format.into()).await,
            Err(error) => Err(error),
        };
        Ok(result.map_err(Into::into))
    }

    async fn frame(
        accessor: &Accessor<PluginCtx, Self>,
        source: Resource<ScopedSource>,
        timestamp_ms: u64,
        image: analysis_source::ImageRequest,
    ) -> wasmtime::Result<Result<Vec<u8>, types::AnalysisError>> {
        let result = match scoped_source(accessor, source) {
            Ok(source) => source.frame(timestamp_ms, image.into()).await,
            Err(error) => Err(error),
        };
        Ok(result.map_err(Into::into))
    }

    async fn image(
        accessor: &Accessor<PluginCtx, Self>,
        source: Resource<ScopedSource>,
        request: analysis_source::ImageRequest,
    ) -> wasmtime::Result<Result<Vec<u8>, types::AnalysisError>> {
        let result = match scoped_source(accessor, source) {
            Ok(source) => source.image(request.into()).await,
            Err(error) => Err(error),
        };
        Ok(result.map_err(Into::into))
    }
}

fn scoped_source(
    accessor: &Accessor<PluginCtx>,
    source: Resource<ScopedSource>,
) -> Result<Arc<ScopedSource>, AnalysisError> {
    accessor
        .with(|mut access| access.get().calls.analysis_source())
        .filter(|_| source.rep() == 0)
        .ok_or(AnalysisError::Denied)
}

struct Caller {
    service: Arc<AnalysisService>,
    owner: AnalysisOwner,
    activation: Option<crate::activation::Activation>,
}

impl Caller {
    fn user(service: &Arc<AnalysisService>, user: UserId) -> Self {
        Self {
            service: service.clone(),
            owner: AnalysisOwner {
                user: Some(user),
                caller: String::new(),
            },
            activation: None,
        }
    }

    fn is_live(&self) -> bool {
        self.activation
            .as_ref()
            .is_none_or(|activation| activation.is_live())
    }

    fn get(accessor: &Accessor<PluginCtx>) -> Result<Self, AnalysisError> {
        accessor.with(|mut access| {
            let user = current_principal(&mut access).ok_or(AnalysisError::Denied)?;
            let ctx = access.get();
            if !ctx.activation.is_live()
                || ctx.calls.current_overdue()
                || !has_capability(&ctx.declared_capabilities, "analysis.request")
            {
                return Err(AnalysisError::Denied);
            }
            Ok(Self {
                service: ctx.analysis.clone().ok_or(AnalysisError::Unavailable)?,
                owner: AnalysisOwner {
                    user: Some(user),
                    caller: ctx.plugin_id.0.clone(),
                },
                activation: Some(ctx.activation.clone()),
            })
        })
    }

    async fn lookup(&self, id: AnalysisJobId) -> Result<AnalysisJob, AnalysisError> {
        let job = self
            .service
            .storage
            .analysis_job(id)
            .await?
            .filter(|job| job.owner == self.owner)
            .ok_or(AnalysisError::Denied)?;
        let (work, _) = self.service.association(&job.target).await?;
        let user = self.owner.user.ok_or(AnalysisError::Denied)?;
        if !self
            .service
            .grants
            .current()
            .analysis()
            .get(&job.provider)
            .is_some_and(|libs| libs.contains(&work.library_id))
            || !self
                .service
                .storage
                .accessible_work_ids(user, &[work.id])
                .await?
                .contains(&work.id)
            || !self.is_live()
        {
            return Err(AnalysisError::Denied);
        }
        Ok(job)
    }

    /// The stored job, once [`Self::lookup`] allows it. Freshness is the
    /// worker's: reading never resolves the source or writes.
    async fn view(&self, id: AnalysisJobId) -> Result<AnalysisView, AnalysisError> {
        self.lookup(id).await.map(view)
    }

    async fn cancel(&self, id: AnalysisJobId) -> Result<bool, AnalysisError> {
        for _ in 0..3 {
            let mut job = self.lookup(id).await?;
            if !matches!(job.state, AnalysisState::Queued { .. }) {
                return Ok(false);
            }
            let expected = Some(job.revision);
            job.state = AnalysisState::Cancelled;
            if self.service.save(&mut job, expected, false).await? {
                return Ok(true);
            }
        }
        Err(AnalysisError::Unavailable)
    }
}

impl wit::Host for PluginCtx {}

impl wit::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn submit(
        accessor: &Accessor<PluginCtx, Self>,
        target: types::Target,
        provider: String,
        contract: String,
        version: u16,
    ) -> wasmtime::Result<Result<String, types::AnalysisError>> {
        let result = async {
            let caller = Caller::get(accessor)?;
            let id = caller
                .service
                .submit(
                    caller.owner.clone(),
                    target.try_into()?,
                    &provider,
                    &contract,
                    version,
                    caller.activation.as_ref(),
                )
                .await?;
            if !caller.is_live() {
                return Err(AnalysisError::Denied);
            }
            Ok(id.0.to_string())
        }
        .await;
        Ok(result.map_err(Into::into))
    }

    async fn status(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Result<wit::JobStatus, types::AnalysisError>> {
        let result = async {
            let view = Caller::get(accessor)?
                .view(AnalysisJobId(parse_id(&id)?))
                .await?;
            let phase = match view.phase {
                AnalysisPhase::Queued => wit::Phase::Queued,
                AnalysisPhase::Complete => wit::Phase::Complete,
                AnalysisPhase::Failed => wit::Phase::Failed,
                AnalysisPhase::Cancelled => wit::Phase::Cancelled,
            };
            Ok(wit::JobStatus {
                phase,
                through_ms: view.through_ms,
            })
        }
        .await;
        Ok(result.map_err(|e: AnalysisError| e.into()))
    }

    async fn read(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Result<Option<wit::AnalysisResult>, types::AnalysisError>> {
        let result = async {
            // `Caller::lookup` admits only the submitting plugin and user,
            // which is all an opaque value's reader needs.
            let job = Caller::get(accessor)?
                .lookup(AnalysisJobId(parse_id(&id)?))
                .await?;
            Ok(guest_result(job))
        }
        .await;
        Ok(result.map_err(|error: AnalysisError| error.into()))
    }

    async fn cancel(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Result<bool, types::AnalysisError>> {
        let result = async {
            Caller::get(accessor)?
                .cancel(AnalysisJobId(parse_id(&id)?))
                .await
        }
        .await;
        Ok(result.map_err(Into::into))
    }
}

fn resolved_target(job: &AnalysisJob) -> AnalysisTarget {
    AnalysisTarget {
        track: job.input.track_index,
        interval: job.input.interval,
        ..job.target.clone()
    }
}

/// A complete job's result for the plugin that submitted it.
fn guest_result(job: AnalysisJob) -> Option<wit::AnalysisResult> {
    let subject = resolved_target(&job).into();
    let AnalysisState::Complete(value) = job.state else {
        return None;
    };
    let value = match value {
        AnalysisValue::Loudness(measured) => types::Payload::Loudness(measured.into()),
        AnalysisValue::Opaque(bytes) => types::Payload::Opaque(bytes),
    };
    let source = match job.input.source {
        AnalysisSourceKind::Audio => types::SourceKind::Audio,
        AnalysisSourceKind::Video => types::SourceKind::Video,
        AnalysisSourceKind::Still => types::SourceKind::Still,
    };
    Some(wit::AnalysisResult {
        subject,
        source,
        contract: job.contract,
        version: job.version,
        provider: job.provider,
        implementation: job.input.implementation,
        model: job.input.model,
        source_revision: job.input.revision,
        value,
    })
}

fn view(job: AnalysisJob) -> AnalysisView {
    let start = job.input.interval.map_or(0, |span| span.start_ms);
    let (phase, through_ms) = match job.state {
        AnalysisState::Queued { through_ms, .. } => (AnalysisPhase::Queued, through_ms),
        AnalysisState::Complete(_) => (
            AnalysisPhase::Complete,
            job.input.interval.map_or(0, |span| span.end_ms),
        ),
        AnalysisState::Failed => (AnalysisPhase::Failed, start),
        AnalysisState::Cancelled => (AnalysisPhase::Cancelled, start),
    };
    let target = resolved_target(&job);
    let value = match job.state {
        AnalysisState::Complete(AnalysisValue::Loudness(measured)) => {
            Some(AnalysisResultValue::Loudness(measured))
        }
        _ => None,
    };
    let result = value.map(|value| AnalysisResult {
        target,
        provider: job.provider,
        contract: job.contract,
        implementation: job.input.implementation,
        model: job.input.model,
        source_revision: job.input.revision,
        value,
    });
    AnalysisView {
        phase,
        through_ms,
        result,
    }
}

fn parse_id(value: &str) -> Result<Uuid, AnalysisError> {
    if value.len() != 36 {
        return Err(AnalysisError::Invalid);
    }
    value.parse().map_err(|_| AnalysisError::Invalid)
}

impl TryFrom<types::Target> for AnalysisTarget {
    type Error = AnalysisError;

    fn try_from(input: types::Target) -> Result<Self, Self::Error> {
        Ok(Self {
            work: WorkId::from_uuid(parse_id(&input.work)?),
            edition: EditionId::from_uuid(parse_id(&input.edition)?),
            file: MediaFileId::from_uuid(parse_id(&input.file)?),
            track: input.track,
            interval: input.interval.map(|span| AnalysisSpan {
                start_ms: span.start_ms,
                end_ms: span.end_ms,
            }),
        })
    }
}

impl From<AnalysisTarget> for types::Target {
    fn from(target: AnalysisTarget) -> Self {
        Self {
            work: target.work.to_string(),
            edition: target.edition.to_string(),
            file: target.file.to_string(),
            track: target.track,
            interval: target.interval.map(Into::into),
        }
    }
}

impl From<AnalysisSpan> for types::Span {
    fn from(span: AnalysisSpan) -> Self {
        Self {
            start_ms: span.start_ms,
            end_ms: span.end_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use noflex_storage_turso::TursoStore;

    use super::*;
    use crate::media::{ChannelLayout, PixelFormat, SampleFormat};

    struct NoDecode;

    #[async_trait]
    impl AnalysisMedia for NoDecode {
        async fn info(
            &self,
            _: Option<UserId>,
            _: LibraryId,
            _: MediaFileId,
        ) -> Result<MediaInfo, MediaError> {
            panic!("denied access reached the media service");
        }

        async fn transform(
            &self,
            _: Option<UserId>,
            _: LibraryId,
            _: MediaFileId,
            _: MediaRevision,
            _: Transform,
        ) -> Result<Vec<u8>, MediaError> {
            panic!("denied access reached the decoder");
        }

        async fn audio(
            &self,
            _: Option<UserId>,
            _: LibraryId,
            _: MediaFileId,
            _: MediaRevision,
            _: AnalysisJobId,
            _: AudioSpan,
        ) -> Result<Vec<u8>, MediaError> {
            panic!("denied access reached the decoder");
        }

        fn release(&self, _: AnalysisJobId) {}
    }

    #[tokio::test]
    async fn video_source_denies_audio_cover_and_frame_at_end() {
        let storage = Arc::new(TursoStore::open_temp().await.unwrap());
        let plugins = Arc::new(RwLock::new(HashMap::new()));
        let service = Arc::new(AnalysisService::new(
            storage,
            Arc::new(NoDecode),
            Arc::default(),
            &plugins,
        ));
        let target = AnalysisTarget {
            work: WorkId::new(),
            edition: EditionId::new(),
            file: MediaFileId::new(),
            track: None,
            interval: None,
        };
        let interval = AnalysisSpan {
            start_ms: 0,
            end_ms: 10_000,
        };
        let job = AnalysisJob {
            id: AnalysisJobId(Uuid::now_v7()),
            revision: AnalysisRevision::default(),
            owner: AnalysisOwner {
                user: Some(UserId::new()),
                caller: "example".into(),
            },
            target,
            provider: "scene-provider".into(),
            contract: "example/scenes".into(),
            version: 1,
            input: AnalysisInput {
                library: LibraryId::new(),
                scan: String::new(),
                revision: String::new(),
                implementation: String::new(),
                model: String::new(),
                source: AnalysisSourceKind::Video,
                track: Some(0),
                track_index: None,
                interval: Some(interval),
            },
            state: AnalysisState::Queued {
                through_ms: 0,
                checkpoint: Vec::new(),
            },
            due_at: OffsetDateTime::now_utc(),
            attempts: 0,
        };
        let source = ScopedSource::new(service, job, Weak::new());
        let request = ImageRequest {
            width: 32,
            height: 32,
            format: PixelFormat::Rgb24,
        };
        assert_eq!(
            source
                .audio(
                    interval.into(),
                    AudioFormat {
                        sample_rate: 8000,
                        layout: ChannelLayout::Mono,
                        sample: SampleFormat::S16Le,
                    }
                )
                .await,
            Err(AnalysisError::Denied)
        );
        assert_eq!(source.image(request).await, Err(AnalysisError::Denied));
        assert_eq!(
            source.frame(interval.end_ms, request).await,
            Err(AnalysisError::Denied)
        );
        assert_eq!(source.audio_reads.load(Ordering::Relaxed), AUDIO_READS);
        assert_eq!(source.pixel_reads.load(Ordering::Relaxed), PIXEL_READS);
    }

    #[tokio::test]
    async fn unreachable_sources_back_off_queued_jobs_and_spare_finished_ones() {
        use noflex_storage::domain::{Edition, Library, MediaFile, Work};

        let store = TursoStore::open_temp().await.unwrap();
        store.migrate().await.unwrap();
        let storage: Arc<dyn Storage> = Arc::new(store);
        let now = OffsetDateTime::now_utc() - time::Duration::seconds(1);
        let library = Library::default();
        let work = Work {
            id: WorkId::new(),
            kind: noflex_core::WorkKind::Movie,
            parent_id: None,
            library_id: library.id,
            title: "Backoff".into(),
            sort_title: "backoff".into(),
            year: None,
            release_date: None,
            overview: None,
            external_ids: vec![],
            index_number: None,
            index_end: None,
            parent_index: None,
            metadata_status: noflex_core::MetadataStatus::Unconfirmed,
            tagline: None,
            original_title: None,
            community_rating: None,
            locked_fields: vec![],
            metadata_provider: None,
            scan_key: None,
            added_at: now,
            updated_at: now,
        };
        let edition = Edition {
            chapters_source: Default::default(),
            id: EditionId::new(),
            work_id: work.id,
            name: "Default".into(),
            runtime_ms: None,
            chapters: vec![],
        };
        let file = MediaFile {
            id: MediaFileId::new(),
            edition_id: edition.id,
            path: "/srv/analysis-backoff.mkv".into(),
            part_index: 0,
            size_bytes: 1024,
            mtime: now,
            container: None,
            probe: serde_json::json!({}).into(),
            subtitle_tracks: Vec::new(),
        };
        storage.upsert_library(&library).await.unwrap();
        storage.upsert_work(&work).await.unwrap();
        storage.upsert_edition(&edition).await.unwrap();
        storage.upsert_media_file(&file).await.unwrap();
        // No grant, so every step finds its source denied.
        let service = Arc::new(AnalysisService::new(
            storage.clone(),
            Arc::new(NoDecode),
            Arc::default(),
            &Arc::new(RwLock::new(HashMap::new())),
        ));
        let job = |contract: &str| AnalysisJob {
            id: AnalysisJobId(Uuid::now_v7()),
            revision: AnalysisRevision::default(),
            owner: AnalysisOwner {
                user: None,
                caller: String::new(),
            },
            target: AnalysisTarget {
                work: work.id,
                edition: edition.id,
                file: file.id,
                track: None,
                interval: None,
            },
            provider: "levels".into(),
            contract: contract.into(),
            version: 0,
            input: AnalysisInput {
                library: library.id,
                scan: media_source_fingerprint(&file.path, file.size_bytes, file.mtime),
                revision: String::new(),
                implementation: String::new(),
                model: String::new(),
                source: AnalysisSourceKind::Audio,
                track: Some(0),
                track_index: Some(0),
                interval: None,
            },
            state: AnalysisState::Queued {
                through_ms: 0,
                checkpoint: Vec::new(),
            },
            due_at: now,
            attempts: 0,
        };
        let stored = |job: &AnalysisJob| {
            let storage = storage.clone();
            let id = job.id;
            async move { storage.analysis_job(id).await.unwrap().unwrap() }
        };

        let mut queued = job(LOUDNESS);
        queued.revision = storage
            .put_analysis_job(&queued, None)
            .await
            .unwrap()
            .unwrap();
        let mut waits = Vec::new();
        for _ in 0..ATTEMPTS {
            let before = OffsetDateTime::now_utc();
            assert!(!service.advance(queued.clone()).await.unwrap());
            queued = stored(&queued).await;
            waits.push((queued.due_at - before).whole_minutes());
        }
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
        assert_eq!(queued.state, AnalysisState::Failed);
        assert_eq!(queued.attempts, ATTEMPTS);

        let mut finished = job(LOUDNESS);
        finished.state = AnalysisState::Complete(AnalysisValue::Loudness(Loudness {
            integrated_lufs: -6.0,
            true_peak_dbtp: -3.0,
            sample_peak_dbfs: -3.0,
            range_lu: 0.0,
            duration_ms: 1_000,
            blocks: 7,
            histogram: vec![0; noflex_storage::loudness::HISTOGRAM_BINS],
            lead_silence_ms: 0,
            trail_silence_ms: 0,
            intro: Vec::new(),
            outro: Vec::new(),
        }));
        finished.revision = storage
            .put_analysis_job(&finished, None)
            .await
            .unwrap()
            .unwrap();
        let before = OffsetDateTime::now_utc();
        service.advance(finished.clone()).await.unwrap();
        let checked = stored(&finished).await;
        assert_eq!((checked.state, checked.attempts), (finished.state, 0));
        assert!(checked.due_at - before >= FRESHNESS - time::Duration::seconds(1));
    }
}
