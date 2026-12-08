// SPDX-License-Identifier: AGPL-3.0-only

//! Viewers' requests for titles outside the library, as storage keeps them:
//! the request and its lifecycle, who else wants it, what was done to it
//! and by whom, and the notifications and watchlists around it.

use std::collections::BTreeMap;

use async_graphql::{Enum, InputObject, SimpleObject};
use noflex_core::{
    ExternalId, MediaRequestId, NotificationId, ProblemReportId, UserId, WorkId, WorkKind,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::query::PageCursor;

/// A title to match by any of its normalized, work-scoped ids of the same kind.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TitleMatch {
    pub kind: WorkKind,
    /// In first-seen order; an empty list has no matches.
    pub ids: Vec<ExternalId>,
}

/// Where a request is in its life. NoFlex's library, never the acquisition
/// service, decides [`Self::Available`] and [`Self::PartiallyAvailable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    /// Waiting for an administrator.
    Pending,
    /// Approved; not yet handed to an acquisition service.
    Approved,
    Rejected,
    /// The service has it and will look when it's due.
    Submitted,
    Searching,
    /// Not released yet; the service watches for it.
    AwaitingRelease,
    Queued,
    Downloading,
    Importing,
    /// Part of it plays in the library.
    PartiallyAvailable,
    /// All of it plays in the library.
    Available,
    Failed,
    Cancelled,
}

impl RequestStatus {
    pub const ALL: [Self; 13] = [
        Self::Pending,
        Self::Approved,
        Self::Rejected,
        Self::Submitted,
        Self::Searching,
        Self::AwaitingRelease,
        Self::Queued,
        Self::Downloading,
        Self::Importing,
        Self::PartiallyAvailable,
        Self::Available,
        Self::Failed,
        Self::Cancelled,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Submitted => "submitted",
            Self::Searching => "searching",
            Self::AwaitingRelease => "awaiting_release",
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Importing => "importing",
            Self::PartiallyAvailable => "partially_available",
            Self::Available => "available",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Whether the request is over: nothing more happens to it.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Rejected | Self::Available | Self::Cancelled)
    }

    /// Whether it's with an acquisition service, whose state is synced.
    pub fn is_in_flight(self) -> bool {
        matches!(
            self,
            Self::Submitted
                | Self::Searching
                | Self::AwaitingRelease
                | Self::Queued
                | Self::Downloading
                | Self::Importing
                | Self::PartiallyAvailable
        )
    }
}

impl std::str::FromStr for RequestStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == s)
            .ok_or_else(|| format!("unknown request status `{s}`"))
    }
}

/// Which acquisition configuration a request asks for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RequestQuality {
    #[default]
    Standard,
    /// A 4K configuration, where one is set up.
    Uhd,
}

impl RequestQuality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Uhd => "uhd",
        }
    }
}

impl std::str::FromStr for RequestQuality {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "standard" => Ok(Self::Standard),
            "uhd" => Ok(Self::Uhd),
            other => Err(format!("unknown request quality `{other}`")),
        }
    }
}

/// Where a request was made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RequestOrigin {
    /// In NoFlex.
    #[default]
    Noflex,
    /// In the acquisition service itself (Seerr), and mirrored here.
    Upstream,
    /// By the requester adding the title to their watchlist.
    Watchlist,
}

/// One episode a request names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, SimpleObject)]
pub struct EpisodeNumber {
    pub season: u32,
    pub episode: u32,
}

/// One download the acquisition service reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
pub struct RequestDownload {
    pub title: String,
    /// In [0, 1].
    pub progress: f32,
    pub size_bytes: Option<u64>,
    pub remaining_bytes: Option<u64>,
    pub eta_seconds: Option<u64>,
    pub message: Option<String>,
    pub failed: bool,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

/// How a request is acquired: the route's and anyone's choices of how its
/// service fetches it. Null and empty leave each to the connection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[serde(default, rename_all = "camelCase")]
pub struct RequestOptions {
    /// Search at once; null leaves it to the connection's default.
    pub search_now: Option<bool>,
    /// The connection's own options (a profile, a folder, tags, a server),
    /// by the keys it describes them under; one left out is its default.
    pub values: Vec<OptionValue>,
}

impl RequestOptions {
    /// What's chosen for `key`, if anything.
    pub fn get(&self, key: &str) -> Option<&[String]> {
        self.values
            .iter()
            .find(|v| v.key == key)
            .map(|v| v.values.as_slice())
    }

    /// These options with `over`'s laid over them: each key it sets, and
    /// `search_now` when it says.
    #[must_use]
    pub fn overlaid(&self, over: &Self) -> Self {
        let mut values = self.values.clone();
        for value in &over.values {
            values.retain(|v| v.key != value.key);
            values.push(value.clone());
        }
        values.retain(|v| !v.values.is_empty());
        values.sort_by(|a, b| a.key.cmp(&b.key));
        Self {
            search_now: over.search_now.or(self.search_now),
            values,
        }
    }
}

/// What was chosen for one of a connection's options.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, SimpleObject, InputObject,
)]
#[graphql(
    name = "AcquisitionOptionValue",
    input_name = "AcquisitionOptionValueInput"
)]
pub struct OptionValue {
    pub key: String,
    /// One value for a choice, a switch (`true` or `false`) or text; any
    /// number for a multi-choice.
    pub values: Vec<String>,
}

/// A viewer's request for a title.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaRequest {
    pub id: MediaRequestId,
    /// `Movie` or `Series`.
    pub kind: WorkKind,
    pub title: String,
    pub year: Option<i32>,
    /// Every id the title carries, in any namespace. Requests of the same
    /// kind sharing any id the title is identified by are for one title.
    pub external_ids: Vec<ExternalId>,
    pub quality: RequestQuality,
    /// Seasons asked for; empty for a film or a whole series.
    pub seasons: Vec<u32>,
    pub episodes: Vec<EpisodeNumber>,
    /// Keep watching for seasons or a release still to come.
    pub monitor_future: bool,
    pub status: RequestStatus,
    pub origin: RequestOrigin,
    pub requested_by: Option<UserId>,
    /// When it was mirrored and its requester has no NoFlex account: who
    /// the service says asked.
    pub requested_by_name: Option<String>,
    /// The administrator who made it for its requester; `None` when the
    /// requester made it. Such a request charges no quota.
    pub made_by: Option<UserId>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub decided_by: Option<UserId>,
    pub decided_at: Option<OffsetDateTime>,
    pub decision_note: Option<String>,
    pub comment: Option<String>,
    /// Its poster, kept in the server's image cache when it was asked for:
    /// the file's name there.
    pub poster: Option<String>,
    /// How many episodes of each season had aired when it was last asked:
    /// season number to count. Empty for a film, or until a discovery
    /// provider could say.
    pub aired: BTreeMap<u32, u32>,
    /// When `aired` was last brought up to date.
    pub aired_checked_at: Option<OffsetDateTime>,
    pub anime: bool,
    pub language: Option<String>,
    /// The library the requester wants it in, when they chose one.
    pub library_id: Option<noflex_core::LibraryId>,
    /// The plugin and connection acquiring it, once routed.
    pub plugin_id: Option<String>,
    pub connection_id: Option<String>,
    pub options: RequestOptions,
    /// The plugin's own reference to it, once submitted.
    pub upstream_ref: Option<String>,
    pub upstream_url: Option<String>,
    /// The service's state, in its words (`downloading`, `missing`).
    pub upstream_state: Option<String>,
    pub monitored: bool,
    pub progress: Option<f32>,
    pub downloads: Vec<RequestDownload>,
    /// The last thing that went wrong, or what the service says.
    pub message: Option<String>,
    /// Submissions or syncs failed in a row.
    pub attempts: u32,
    /// When the reconciler looks at it next; `None` once final.
    pub next_sync_at: Option<OffsetDateTime>,
    pub last_synced_at: Option<OffsetDateTime>,
    /// The library work that fulfils it, once there is one.
    pub work_id: Option<WorkId>,
}

/// Which requests [`crate::Storage::list_media_requests`] lists.
#[derive(Debug, Clone, Default)]
pub struct RequestFilter {
    /// Requests this user made or also asked for.
    pub user: Option<UserId>,
    /// Any of these; empty for any status.
    pub statuses: Vec<RequestStatus>,
    pub kind: Option<WorkKind>,
    /// Newest first; keyset-paginated.
    pub limit: u32,
    pub cursor: Option<PageCursor>,
}

/// What was done to a request, by whom: the audit trail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
pub struct RequestEvent {
    #[graphql(skip)]
    pub request_id: MediaRequestId,
    pub at: OffsetDateTime,
    /// The user who acted; null for the server (a sync, a scan).
    pub actor: Option<UserId>,
    /// `created`, `mirrored`, `approved`, `rejected`, `edited`, `merged`,
    /// `submitted`, `status`, `cancelled`, `left`, `retried`, `joined`,
    /// `available`, `failed`.
    pub action: String,
    pub from_status: Option<RequestStatus>,
    pub to_status: Option<RequestStatus>,
    pub detail: Option<String>,
    /// What an administrator's edit changed, field by field.
    pub changes: Vec<RequestFieldChange>,
}

/// What an administrator can change on a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RequestField {
    Quality,
    Seasons,
    MonitorFuture,
    /// The acquisition connection.
    Service,
    SearchNow,
    /// One of the connection's own options; the change's `key` says which.
    Option,
}

impl RequestField {
    /// Whether the requester sees this change: what they asked for, not
    /// how it's fetched.
    pub fn is_viewers(self) -> bool {
        matches!(self, Self::Quality | Self::Seasons | Self::MonitorFuture)
    }
}

/// One field an edit changed, as it read before and after; null is the
/// default (the route's or the connection's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct RequestFieldChange {
    pub field: RequestField,
    /// For an `OPTION`, its key on the connection.
    #[serde(default)]
    pub key: Option<String>,
    /// What the field is called, as the connection named an option then.
    #[serde(default)]
    pub label: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// What a notification is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    RequestApproved,
    RequestRejected,
    RequestAvailable,
    RequestPartiallyAvailable,
    RequestFailed,
    /// For administrators: a request waits for a decision.
    RequestPending,
    /// What a request asks for changed: an administrator edited it, or
    /// someone else asking for more of the title widened it.
    RequestChanged,
    /// A title added to the watchlist wasn't requested, and why.
    WatchlistNotRequested,
    /// For administrators: a viewer reported a problem.
    ReportCreated,
    /// Someone wrote in a report's thread, or joined it.
    ReportCommented,
    ReportResolved,
    ReportReopened,
}

impl NotificationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RequestApproved => "request_approved",
            Self::RequestRejected => "request_rejected",
            Self::RequestAvailable => "request_available",
            Self::RequestPartiallyAvailable => "request_partially_available",
            Self::RequestFailed => "request_failed",
            Self::RequestPending => "request_pending",
            Self::RequestChanged => "request_changed",
            Self::WatchlistNotRequested => "watchlist_not_requested",
            Self::ReportCreated => "report_created",
            Self::ReportCommented => "report_commented",
            Self::ReportResolved => "report_resolved",
            Self::ReportReopened => "report_reopened",
        }
    }
}

impl std::str::FromStr for NotificationKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        [
            Self::RequestApproved,
            Self::RequestRejected,
            Self::RequestAvailable,
            Self::RequestPartiallyAvailable,
            Self::RequestFailed,
            Self::RequestPending,
            Self::RequestChanged,
            Self::WatchlistNotRequested,
            Self::ReportCreated,
            Self::ReportCommented,
            Self::ReportResolved,
            Self::ReportReopened,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
        .ok_or_else(|| format!("unknown notification kind `{s}`"))
    }
}

/// Something one user is told.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
pub struct Notification {
    pub id: NotificationId,
    #[graphql(skip)]
    pub user_id: UserId,
    pub kind: NotificationKind,
    pub title: String,
    pub body: Option<String>,
    pub request_id: Option<MediaRequestId>,
    /// The problem report it's about.
    pub report_id: Option<ProblemReportId>,
    pub work_id: Option<WorkId>,
    pub created_at: OffsetDateTime,
    pub read_at: Option<OffsetDateTime>,
}

/// A title on a user's watchlist, in the library or not. One user's items
/// of a kind never share an id the title is identified by: adding the same
/// title again updates the item already there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchlistItem {
    pub user_id: UserId,
    /// NoFlex's own opaque key for the item, unique per user.
    pub key: String,
    pub kind: WorkKind,
    pub title: String,
    pub year: Option<i32>,
    pub external_ids: Vec<ExternalId>,
    /// The file name of its poster in the server's image cache.
    pub poster: Option<String>,
    pub added_at: OffsetDateTime,
}

/// What an administrator allows one user to request, over the server's
/// defaults: `None` fields follow the defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RequestPolicyOverride {
    pub discover: Option<bool>,
    pub request_movies: Option<bool>,
    pub request_series: Option<bool>,
    pub request_uhd: Option<bool>,
    pub auto_approve_movies: Option<bool>,
    pub auto_approve_series: Option<bool>,
    pub auto_approve_uhd: Option<bool>,
    /// Choose profiles, folders and servers when requesting.
    pub advanced: Option<bool>,
    pub movie_quota: Option<u32>,
    pub series_quota: Option<u32>,
    pub quota_days: Option<u32>,
    /// No quota at all.
    pub unlimited: Option<bool>,
    /// Request what they add to their watchlist, when they opt in.
    pub auto_request_watchlist: Option<bool>,
    /// Report problems with what's in the library.
    pub report_problems: Option<bool>,
}
