// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{EditionId, LibraryId, MediaFileId, UserId, WorkId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

/// An opaque identifier for one analysis request, stable across reanalysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AnalysisJobId(pub Uuid);

/// The version of a stored [`AnalysisJob`]. The store mints a new one on
/// every write, so comparing it detects any write in between.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AnalysisRevision(pub Uuid);

impl AnalysisRevision {
    /// A revision no write has used, for a store to mint.
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

/// File-relative, half-open time bounds in milliseconds.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, async_graphql::SimpleObject,
)]
#[graphql(name = "MediaAnalysisSpan")]
pub struct AnalysisSpan {
    pub start_ms: u64,
    pub end_ms: u64,
}

/// The exact subject an analysis caller requested.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, async_graphql::SimpleObject)]
#[graphql(name = "MediaAnalysisTarget")]
pub struct AnalysisTarget {
    pub work: WorkId,
    pub edition: EditionId,
    pub file: MediaFileId,
    pub track: Option<u32>,
    pub interval: Option<AnalysisSpan>,
}

/// The single decoded media kind a provider is granted for a job.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnalysisSourceKind {
    /// PCM from one audio track.
    #[default]
    Audio,
    /// Frames from one video track.
    Video,
    /// The pixels of a still image or attached cover.
    Still,
}

/// A worker checks `scan` in the publication transaction and `revision`
/// against the confined open file before and after work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisInput {
    /// The library holding the target when the input was resolved.
    pub library: LibraryId,
    /// The scanned file's fingerprint, from
    /// [`media_source_fingerprint`](crate::canonical::media_source_fingerprint).
    pub scan: String,
    /// The hex revision of the file's bytes the worker opened.
    pub revision: String,
    /// The provider's version and binary hash.
    pub implementation: String,
    /// The model the provider's claim names.
    pub model: String,
    /// The decoded kind the provider may read.
    pub source: AnalysisSourceKind,
    /// Ordinal among tracks of this kind, absent for a still.
    pub track: Option<u32>,
    /// Source-wide stream index, when known to the scanner.
    pub track_index: Option<u32>,
    /// No timeline for a still image or attached cover.
    pub interval: Option<AnalysisSpan>,
}

/// The user and plugin that made a request. A service request has no user
/// and is not accessible to a guest through the job read API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisOwner {
    /// The user it was requested for; `None` for a service request.
    pub user: Option<UserId>,
    /// The requesting plugin's ID, or empty for a client or the host.
    pub caller: String,
}

/// The `noflex/loudness` contract's result: EBU R128 loudness (ITU-R
/// BS.1770-4) of one audio track and what a crossfade reads from its edges,
/// as the WIT `loudness` record describes. Levels of silence are -120.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, async_graphql::SimpleObject)]
#[graphql(name = "MediaAnalysisLoudness")]
pub struct Loudness {
    /// Gated integrated loudness, LUFS.
    pub integrated_lufs: f32,
    /// Highest level of the signal oversampled four times, dBTP.
    pub true_peak_dbtp: f32,
    /// Highest sample, dBFS.
    pub sample_peak_dbfs: f32,
    /// Loudness range, LU (EBU Tech 3342).
    pub range_lu: f32,
    /// Audio measured, which can end before the container's duration.
    pub duration_ms: u64,
    /// 400 ms gating blocks measured, every 100 ms.
    #[graphql(skip)]
    pub blocks: u32,
    /// Blocks of at least -70 LUFS, counted in
    /// [`HISTOGRAM_BINS`](crate::loudness::HISTOGRAM_BINS) 0.1 LU bins.
    #[graphql(skip)]
    pub histogram: Vec<u32>,
    /// Time before the first 100 ms louder than silence: 30 LU under the
    /// integrated loudness, and never louder than -70 LUFS.
    pub lead_silence_ms: u32,
    /// Time after the last 100 ms louder than silence.
    pub trail_silence_ms: u32,
    /// Short-term loudness every 100 ms over the first 30 s, in hundredths
    /// of a LU; `MediaFile.loudness` shows it.
    #[graphql(skip)]
    pub intro: Vec<i16>,
    /// The same over the last 30 s.
    #[graphql(skip)]
    pub outro: Vec<i16>,
}

/// Result data trusted only after validation against the requested contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AnalysisValue {
    /// The `noflex/loudness` contract's result.
    Loudness(Loudness),
    /// An extension contract's bytes, read only by the requesting plugin.
    Opaque(Vec<u8>),
}

/// Durable state. Checkpoints and final results belong to this input only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AnalysisState {
    /// Waiting for, or between, the provider's steps.
    Queued {
        /// How far into the interval the provider has got.
        through_ms: u64,
        /// The provider's opaque state for its next step.
        checkpoint: Vec<u8>,
    },
    /// Finished with a validated result.
    Complete(AnalysisValue),
    /// The provider failed or returned an invalid result.
    Failed,
    /// Its owner cancelled it before it finished.
    Cancelled,
}

/// One bounded, attributed analysis job. Mutable updates compare `revision`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisJob {
    /// Derived from the request, so asking again finds the same job.
    pub id: AnalysisJobId,
    /// The stored version, which the store sets on every write.
    pub revision: AnalysisRevision,
    /// Who asked.
    pub owner: AnalysisOwner,
    /// What to analyse.
    pub target: AnalysisTarget,
    /// The analysing plugin's ID.
    pub provider: String,
    /// The analysis contract, such as `noflex/loudness`.
    pub contract: String,
    /// The contract's major version.
    pub version: u16,
    /// What the current progress or result was computed from.
    pub input: AnalysisInput,
    /// Progress or outcome.
    pub state: AnalysisState,
    /// When the worker next steps the job or checks a result is fresh.
    pub due_at: OffsetDateTime,
    /// Steps in a row that couldn't run (the source or provider unavailable,
    /// or a step timed out); progress or a restart resets it.
    pub attempts: u32,
}

impl AnalysisJob {
    /// Reset progress when the bytes, model or implementation changes.
    pub fn restart(&mut self, input: AnalysisInput) {
        self.state = AnalysisState::Queued {
            through_ms: input.interval.map_or(0, |span| span.start_ms),
            checkpoint: Vec::new(),
        };
        self.input = input;
        self.due_at = OffsetDateTime::now_utc();
        self.attempts = 0;
    }
}
