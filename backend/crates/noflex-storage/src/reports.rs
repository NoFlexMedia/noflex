// SPDX-License-Identifier: AGPL-3.0-only

//! Viewers' reports of problems with something in the library, as storage
//! keeps them: what was reported and what was captured with it, who else
//! sees the same problem, and the thread viewers and administrators write
//! in. Reports name NoFlex's own works, editions and files, never a
//! provider's ids.

use async_graphql::Enum;
use noflex_core::{EditionId, LibraryId, MediaFileId, ProblemReportId, UserId, WorkId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{domain::MediaFile, query::PageCursor};

/// What kind of problem a viewer reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
#[graphql(name = "ProblemCategory")]
pub enum ProblemCategory {
    Video,
    Audio,
    Subtitles,
    /// It won't play at all.
    Playback,
    /// The wrong title or details: a bad match, wrong artwork or
    /// description.
    Metadata,
    Other,
}

impl ProblemCategory {
    pub const ALL: [Self; 6] = [
        Self::Video,
        Self::Audio,
        Self::Subtitles,
        Self::Playback,
        Self::Metadata,
        Self::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Subtitles => "subtitles",
            Self::Playback => "playback",
            Self::Metadata => "metadata",
            Self::Other => "other",
        }
    }

    /// How a viewer reads it, in sentence case.
    pub fn label(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Subtitles => "Subtitles",
            Self::Playback => "Won’t play",
            Self::Metadata => "Wrong title or details",
            Self::Other => "Other",
        }
    }
}

impl std::str::FromStr for ProblemCategory {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .ok_or_else(|| format!("unknown problem category `{s}`"))
    }
}

/// Whether anyone still has to look at a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
#[graphql(name = "ProblemReportStatus")]
pub enum ReportStatus {
    Open,
    Resolved,
}

impl ReportStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resolved => "resolved",
        }
    }
}

impl std::str::FromStr for ReportStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "open" => Ok(Self::Open),
            "resolved" => Ok(Self::Resolved),
            other => Err(format!("unknown report status `{other}`")),
        }
    }
}

/// What the player was doing when the viewer reported from it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReportPlayback {
    /// Where in the file, from its start.
    pub position_ms: Option<u64>,
    /// The audio and subtitle tracks chosen, as the player named them.
    pub audio: Option<String>,
    pub subtitles: Option<String>,
    /// How it was served: the transcoder's `PlaybackPlanKind`, as serde
    /// names it (`DirectPlay`, `TranscodeVideo`).
    pub plan: Option<String>,
    /// Why it wasn't played as it is: `TranscodeReason`s, named the same
    /// way.
    pub reasons: Vec<String>,
}

/// A viewer's report of a problem.
#[derive(Debug, Clone, PartialEq)]
pub struct ProblemReport {
    pub id: ProblemReportId,
    pub category: ProblemCategory,
    pub status: ReportStatus,
    /// What was reported: a film, a series, or one of its episodes.
    pub work_id: WorkId,
    /// The edition and file it was about, when one was playing or chosen.
    pub edition_id: Option<EditionId>,
    pub media_file_id: Option<MediaFileId>,
    /// [`file_signature`] of the file when it was reported, so a report can
    /// say the file has changed since.
    pub file_signature: Option<String>,
    pub reported_by: Option<UserId>,
    pub description: Option<String>,
    pub playback: Option<ReportPlayback>,
    /// The app and device it was reported from, as the session names them.
    pub client: Option<String>,
    pub device: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
    pub resolved_by: Option<UserId>,
    pub resolution_note: Option<String>,
}

/// Which reports [`crate::Storage::list_problem_reports`] lists.
#[derive(Debug, Clone)]
pub struct ReportFilter {
    /// Whose access the listing is filtered by: reports on works they can't
    /// see are left out, administrators included.
    pub viewer: UserId,
    /// Reports this user made or joined.
    pub user: Option<UserId>,
    pub status: Option<ReportStatus>,
    pub category: Option<ProblemCategory>,
    /// Reports on works in this library.
    pub library: Option<LibraryId>,
    /// Newest first; keyset-paginated.
    pub limit: u32,
    pub cursor: Option<PageCursor>,
}

impl ReportFilter {
    pub fn new(viewer: UserId) -> Self {
        Self {
            viewer,
            user: None,
            status: None,
            category: None,
            library: None,
            limit: 30,
            cursor: None,
        }
    }
}

/// What one entry in a report's thread is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
#[graphql(name = "ProblemReportAction")]
pub enum ReportEntryKind {
    /// The report itself, with its description.
    Created,
    /// Someone else seeing the same problem, with what they see.
    Joined,
    Commented,
    /// With the administrator's note.
    Resolved,
    Reopened,
}

impl ReportEntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Joined => "joined",
            Self::Commented => "commented",
            Self::Resolved => "resolved",
            Self::Reopened => "reopened",
        }
    }
}

impl std::str::FromStr for ReportEntryKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        [
            Self::Created,
            Self::Joined,
            Self::Commented,
            Self::Resolved,
            Self::Reopened,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
        .ok_or_else(|| format!("unknown report entry `{s}`"))
    }
}

/// One entry in a report's thread, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportEntry {
    pub report_id: ProblemReportId,
    pub at: OffsetDateTime,
    /// Who wrote or did it; `None` once their account is gone.
    pub actor: Option<UserId>,
    pub kind: ReportEntryKind,
    pub body: Option<String>,
}

/// What [`crate::Storage::file_problem_report`] did with a report.
#[derive(Debug, Clone, PartialEq)]
pub enum FiledReport {
    /// It's a new report.
    Created(ProblemReport),
    /// An open report of the same problem with the same work was there
    /// already, and the reporter joined it. `added` is false when they had
    /// reported or joined it before, in which case nothing was recorded.
    Joined { report: ProblemReport, added: bool },
}

/// What a media file is, enough to tell it was replaced or analysed again:
/// its size, modification time and what probing it found. Compared, never
/// parsed.
pub fn file_signature(file: &MediaFile) -> String {
    // FNV-1a: stable across builds and platforms, unlike std's hasher.
    let probe = file.probe.0.to_string();
    let hash = probe.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!(
        "{}:{}:{hash:016x}",
        file.size_bytes,
        file.mtime.unix_timestamp_nanos()
    )
}
