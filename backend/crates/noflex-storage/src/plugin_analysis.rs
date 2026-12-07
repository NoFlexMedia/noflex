// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{EditionId, LibraryId, MediaFileId, UserId, WorkId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

/// An opaque identifier for one analysis request, stable across reanalysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
    #[default]
    Audio,
    Video,
    Still,
}

/// A worker checks `scan` in the publication transaction and `revision`
/// against the confined open file before and after work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisInput {
    pub library: LibraryId,
    pub scan: String,
    pub revision: String,
    pub implementation: String,
    pub model: String,
    #[serde(default)]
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
    pub user: Option<UserId>,
    pub caller: String,
}

/// Result data trusted only after validation against the requested contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AnalysisValue {
    Loudness { rms_dbfs: f32, peak_dbfs: f32 },
    Opaque(Vec<u8>),
}

/// Durable state. Checkpoints and final results belong to this input only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AnalysisState {
    Queued {
        through_ms: u64,
        checkpoint: Vec<u8>,
    },
    Complete(AnalysisValue),
    Failed,
    Cancelled,
}

/// One bounded, attributed analysis job. Mutable updates compare `revision`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisJob {
    pub id: AnalysisJobId,
    pub revision: AnalysisRevision,
    pub owner: AnalysisOwner,
    pub target: AnalysisTarget,
    pub provider: String,
    pub contract: String,
    pub version: u16,
    pub input: AnalysisInput,
    pub state: AnalysisState,
    pub due_at: OffsetDateTime,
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
    }
}
