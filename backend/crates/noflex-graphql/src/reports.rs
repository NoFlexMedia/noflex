// SPDX-License-Identifier: AGPL-3.0-only
//
// Viewers' reports of problems with what's in the library, as viewers and
// administrators see them. Decisions live in
// `noflex_plugin_host::reports::ReportService`; this is its surface.

use std::sync::Arc;

use async_graphql::{
    Context, InputObject, Object, SimpleObject,
    connection::{Connection, Edge},
};
use noflex_core::{EditionId, LibraryId, MediaFileId, ProblemReportId, UserId, WorkId};
use noflex_plugin_host::reports::{NewReport, ReportError, ReportService};
use noflex_storage::{
    Storage,
    domain::{Edition, MediaFile, User, Work},
    query::PageCursor,
    reports::{
        ProblemCategory, ProblemReport, ReportEntry, ReportEntryKind, ReportFilter, ReportPlayback,
        ReportStatus, file_signature,
    },
};
use noflex_transcoder::{PlaybackPlanKind, PlaybackReason, TranscodeReason};

use crate::{access, error::gql_err, requests::caller};

/// A report mutation's refusal, with a code clients can branch on.
pub const REPORT_REFUSED: &str = "REPORT_REFUSED";

pub(crate) fn service<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<ReportService>> {
    ctx.data::<Arc<ReportService>>()
        .map_err(|_| async_graphql::Error::new("reports aren’t available on this server"))
}

fn refused(e: ReportError) -> async_graphql::Error {
    use async_graphql::ErrorExtensions as _;
    match e {
        ReportError::Storage(error) => {
            tracing::warn!(%error, "report storage failed");
            async_graphql::Error::new("internal server error")
        }
        other => async_graphql::Error::new(other.to_string())
            .extend_with(|_, ext| ext.set("code", REPORT_REFUSED)),
    }
}

fn storage<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
}

/// A viewer's report of a problem, as its reporter, someone who joined it,
/// or an administrator sees it.
#[derive(Clone)]
pub struct ProblemReportView(pub ProblemReport);

impl ProblemReportView {
    /// Whether the caller reported or joined it, or administers the
    /// server: who reads its thread and who filed it.
    async fn involved(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let user = access::request_user(ctx)?;
        if user.is_admin || self.0.reported_by == Some(user.user_id) {
            return Ok(true);
        }
        Ok(storage(ctx)?
            .report_watchers(self.0.id)
            .await
            .map_err(gql_err)?
            .contains(&user.user_id))
    }
}

#[Object(name = "ProblemReport")]
impl ProblemReportView {
    async fn id(&self) -> ProblemReportId {
        self.0.id
    }
    async fn category(&self) -> ProblemCategory {
        self.0.category
    }
    async fn status(&self) -> ReportStatus {
        self.0.status
    }
    /// What the reporter said, if anything.
    async fn description(&self) -> Option<&str> {
        self.0.description.as_deref()
    }
    async fn created_at(&self) -> time::OffsetDateTime {
        self.0.created_at
    }
    async fn updated_at(&self) -> time::OffsetDateTime {
        self.0.updated_at
    }
    async fn resolved_at(&self) -> Option<time::OffsetDateTime> {
        self.0.resolved_at
    }
    /// What the administrator said resolving it.
    async fn resolution_note(&self) -> Option<&str> {
        self.0.resolution_note.as_deref()
    }
    /// The app and the device it was reported from. Administrators and
    /// whoever is following it.
    async fn client(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<&str>> {
        Ok(self
            .involved(ctx)
            .await?
            .then_some(self.0.client.as_deref())
            .flatten())
    }
    async fn device(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<&str>> {
        Ok(self
            .involved(ctx)
            .await?
            .then_some(self.0.device.as_deref())
            .flatten())
    }
    /// What was reported, while the caller can see it: a film, a series, or
    /// an episode.
    async fn work(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Work>> {
        let storage = storage(ctx)?;
        match storage.get_work(self.0.work_id).await.map_err(gql_err)? {
            Some(work) => access::visible_work(storage, access::request_user(ctx)?, work).await,
            None => Ok(None),
        }
    }
    /// The work as a viewer reads it: a film's with its year, an episode's
    /// with its series and number.
    async fn title(&self, ctx: &Context<'_>) -> async_graphql::Result<String> {
        let storage = storage(ctx)?;
        let Some(work) = storage.get_work(self.0.work_id).await.map_err(gql_err)? else {
            return Ok(String::new());
        };
        Ok(service(ctx)?.title(&work).await)
    }
    /// The version it was about, while it's there.
    async fn edition(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Edition>> {
        let Some(id) = self.0.edition_id else {
            return Ok(None);
        };
        storage(ctx)?.get_edition(id).await.map_err(gql_err)
    }
    /// The file it was about, while it's there.
    async fn media_file(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<MediaFile>> {
        let Some(id) = self.0.media_file_id else {
            return Ok(None);
        };
        storage(ctx)?.media_file_by_id(id).await.map_err(gql_err)
    }
    /// Whether the file it was about was replaced, removed or analysed
    /// again since: what was reported may be fixed.
    async fn file_changed(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let Some(then) = &self.0.file_signature else {
            return Ok(false);
        };
        let Some(id) = self.0.media_file_id else {
            return Ok(true);
        };
        Ok(
            match storage(ctx)?.media_file_by_id(id).await.map_err(gql_err)? {
                Some(file) => file_signature(&file) != *then,
                None => true,
            },
        )
    }
    /// What the player was doing, when it was reported from the player.
    async fn playback(&self) -> Option<ProblemPlayback> {
        self.0.playback.as_ref().map(ProblemPlayback::from)
    }
    /// Who reported it. Administrators only; see `mine`.
    async fn reported_by(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<User>> {
        if !access::request_user(ctx)?.is_admin {
            return Ok(None);
        }
        match self.0.reported_by {
            Some(id) => storage(ctx)?.get_user(id).await.map_err(gql_err),
            None => Ok(None),
        }
    }
    /// Whether the caller reported it.
    async fn mine(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        Ok(self.0.reported_by == Some(access::user(ctx)?))
    }
    /// Whether the caller reported it or joined it, and so hears of it.
    async fn following(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let user = access::user(ctx)?;
        Ok(self.0.reported_by == Some(user)
            || storage(ctx)?
                .report_watchers(self.0.id)
                .await
                .map_err(gql_err)?
                .contains(&user))
    }
    /// How many others reported the same problem.
    async fn also_reported_by(&self, ctx: &Context<'_>) -> async_graphql::Result<u32> {
        let watchers = storage(ctx)?
            .report_watchers(self.0.id)
            .await
            .map_err(gql_err)?;
        Ok(u32::try_from(watchers.len()).unwrap_or(u32::MAX))
    }
    /// Its thread, oldest first: the report, who joined, comments, and
    /// resolving and reopening. Empty for anyone not following it.
    async fn thread(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<ProblemReportEntry>> {
        if !self.involved(ctx).await? {
            return Ok(Vec::new());
        }
        let me = access::user(ctx)?;
        let storage = storage(ctx)?;
        let entries = storage.report_entries(self.0.id).await.map_err(gql_err)?;
        let mut people: std::collections::HashMap<UserId, Option<User>> = Default::default();
        let mut out = Vec::with_capacity(entries.len());
        for entry in entries {
            let author = match entry.actor {
                Some(id) => match people.get(&id) {
                    Some(user) => user.clone(),
                    None => {
                        let user = storage.get_user(id).await.map_err(gql_err)?;
                        people.insert(id, user.clone());
                        user
                    }
                },
                None => None,
            };
            out.push(ProblemReportEntry::new(entry, author.as_ref(), me));
        }
        Ok(out)
    }
}

/// What the player was doing when a problem was reported from it.
#[derive(SimpleObject)]
pub struct ProblemPlayback {
    /// Where in the file, from its start.
    pub position_ms: Option<u64>,
    /// The audio and subtitle tracks chosen, as the player named them.
    pub audio: Option<String>,
    pub subtitles: Option<String>,
    /// How it was served; null when the player didn't say.
    pub plan: Option<PlaybackPlanKind>,
    /// Why it wasn't played as it is.
    pub reasons: Vec<PlaybackReason>,
}

impl From<&ReportPlayback> for ProblemPlayback {
    fn from(p: &ReportPlayback) -> Self {
        Self {
            position_ms: p.position_ms,
            audio: p.audio.clone(),
            subtitles: p.subtitles.clone(),
            plan: p
                .plan
                .as_ref()
                .and_then(|plan| serde_json::from_value(plan.clone().into()).ok()),
            reasons: p
                .reasons
                .iter()
                .filter_map(|r| serde_json::from_value::<TranscodeReason>(r.clone().into()).ok())
                .map(|code| PlaybackReason {
                    code,
                    description: code.description().to_string(),
                })
                .collect(),
        }
    }
}

/// One entry in a report's thread.
#[derive(SimpleObject)]
pub struct ProblemReportEntry {
    pub at: time::OffsetDateTime,
    pub action: ReportEntryKind,
    /// The description, comment or note.
    pub body: Option<String>,
    /// Who wrote it, by the name they show; null once their account is
    /// gone.
    pub author: Option<String>,
    /// Whether an administrator wrote it.
    pub from_admin: bool,
    /// Whether the caller wrote it.
    pub mine: bool,
}

impl ProblemReportEntry {
    fn new(entry: ReportEntry, author: Option<&User>, me: UserId) -> Self {
        Self {
            at: entry.at,
            action: entry.kind,
            body: entry.body,
            author: author.map(|u| u.display_name.clone().unwrap_or_else(|| u.username.clone())),
            from_admin: author.is_some_and(|u| u.is_admin),
            mine: entry.actor == Some(me),
        }
    }
}

/// What the player was doing, as a client reports it.
#[derive(InputObject, Default)]
struct ProblemPlaybackInput {
    position_ms: Option<u64>,
    /// The audio track playing, as the player names it ("English 5.1").
    audio: Option<String>,
    /// The subtitle track showing, named the same way ("English SDH");
    /// null when none is. Each name is trimmed to 200 characters, and an
    /// empty one is null.
    subtitles: Option<String>,
    /// The session's `decision.plan` and its reasons' codes: ids, never
    /// labels.
    plan: Option<PlaybackPlanKind>,
    #[graphql(default)]
    reasons: Vec<TranscodeReason>,
}

impl From<ProblemPlaybackInput> for ReportPlayback {
    fn from(i: ProblemPlaybackInput) -> Self {
        let name = |v: serde_json::Result<serde_json::Value>| match v {
            Ok(serde_json::Value::String(s)) => Some(s),
            _ => None,
        };
        let label = |s: Option<String>| {
            s.map(|s| s.trim().chars().take(200).collect::<String>())
                .filter(|s| !s.is_empty())
        };
        Self {
            position_ms: i.position_ms,
            audio: label(i.audio),
            subtitles: label(i.subtitles),
            plan: i.plan.and_then(|p| name(serde_json::to_value(p))),
            reasons: i
                .reasons
                .into_iter()
                .filter_map(|r| name(serde_json::to_value(r)))
                .collect(),
        }
    }
}

#[derive(InputObject)]
struct ReportProblemInput {
    /// A film, a series, or an episode.
    work_id: WorkId,
    /// The version and file it's about, when one was playing or chosen.
    edition_id: Option<EditionId>,
    media_file_id: Option<MediaFileId>,
    category: ProblemCategory,
    description: Option<String>,
    /// From the player: what it was doing.
    playback: Option<ProblemPlaybackInput>,
}

#[derive(SimpleObject)]
struct ReportProblemResult {
    report: ProblemReportView,
    /// It joined an open report of the same problem rather than making
    /// one.
    joined: bool,
}

#[derive(Default)]
pub(crate) struct ReportsQuery;

#[Object]
impl ReportsQuery {
    /// Every report on what the caller can see, newest first, narrowed by
    /// status, category and library. Administrators only.
    async fn problem_reports(
        &self,
        ctx: &Context<'_>,
        status: Option<ReportStatus>,
        category: Option<ProblemCategory>,
        library_id: Option<LibraryId>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, ProblemReportView>> {
        let admin = access::require_admin(ctx)?;
        page(
            ctx,
            ReportFilter {
                status,
                category,
                library: library_id,
                limit: limit(first),
                cursor: after.map(PageCursor),
                ..ReportFilter::new(admin.user_id)
            },
        )
        .await
    }

    /// The caller's reports and those they joined, newest first.
    async fn my_problem_reports(
        &self,
        ctx: &Context<'_>,
        status: Option<ReportStatus>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, ProblemReportView>> {
        let user = access::user(ctx)?;
        page(
            ctx,
            ReportFilter {
                user: Some(user),
                status,
                limit: limit(first),
                cursor: after.map(PageCursor),
                ..ReportFilter::new(user)
            },
        )
        .await
    }

    /// One report the caller made or joined, or, for an administrator,
    /// any.
    async fn problem_report(
        &self,
        ctx: &Context<'_>,
        id: ProblemReportId,
    ) -> async_graphql::Result<Option<ProblemReportView>> {
        let user = caller(ctx).await?;
        match service(ctx)?.visible(&user, id).await {
            Ok(report) => Ok(Some(ProblemReportView(report))),
            Err(ReportError::NotFound) => Ok(None),
            Err(e) => Err(refused(e)),
        }
    }

    /// The open report of `category` about `workId`, which reporting it
    /// again would join; null when there's none, or the caller can't see
    /// the work.
    async fn open_problem_report(
        &self,
        ctx: &Context<'_>,
        work_id: WorkId,
        category: ProblemCategory,
    ) -> async_graphql::Result<Option<ProblemReportView>> {
        let user = access::request_user(ctx)?;
        let storage = storage(ctx)?;
        if !noflex_storage::access::user_can_access_work(storage.as_ref(), user, work_id)
            .await
            .map_err(gql_err)?
        {
            return Ok(None);
        }
        Ok(storage
            .open_problem_report(work_id, category)
            .await
            .map_err(gql_err)?
            .map(ProblemReportView))
    }

    /// How many reports are open. Administrators only.
    async fn open_problem_report_count(&self, ctx: &Context<'_>) -> async_graphql::Result<u32> {
        let admin = access::require_admin(ctx)?;
        storage(ctx)?
            .count_open_problem_reports(admin.user_id)
            .await
            .map_err(gql_err)
    }
}

fn limit(first: Option<i32>) -> u32 {
    first.map_or(30, |f| f.clamp(1, 100) as u32)
}

async fn page(
    ctx: &Context<'_>,
    filter: ReportFilter,
) -> async_graphql::Result<Connection<String, ProblemReportView>> {
    let page = storage(ctx)?
        .list_problem_reports(&filter)
        .await
        .map_err(gql_err)?;
    let mut connection = Connection::new(false, page.next_cursor.is_some());
    connection.edges.extend(
        page.items
            .into_iter()
            .map(|r| Edge::new(r.id.to_string(), ProblemReportView(r))),
    );
    Ok(connection)
}

#[derive(Default)]
pub(crate) struct ReportsMutation;

#[Object]
impl ReportsMutation {
    /// Report a problem with a title or an episode. The app and device come
    /// from the caller's session. When an open report of the same problem
    /// with the same work is there already, the caller joins it instead,
    /// and their description goes in its thread.
    async fn report_problem(
        &self,
        ctx: &Context<'_>,
        input: ReportProblemInput,
    ) -> async_graphql::Result<ReportProblemResult> {
        let user = caller(ctx).await?;
        let session = match noflex_storage::access::caller_session(ctx) {
            Some(id) => storage(ctx)?.get_session(id).await.map_err(gql_err)?,
            None => None,
        };
        let (client, device) = session.map_or((None, None), |s| (s.client, s.device));
        let (report, joined) = service(ctx)?
            .file(
                &user,
                NewReport {
                    work: input.work_id,
                    edition: input.edition_id,
                    media_file: input.media_file_id,
                    category: input.category,
                    description: input.description,
                    playback: input.playback.map(ReportPlayback::from),
                    client,
                    device,
                },
            )
            .await
            .map_err(refused)?;
        Ok(ReportProblemResult {
            report: ProblemReportView(report),
            joined,
        })
    }

    /// Write in a report's thread, as its reporter, someone who joined it,
    /// or an administrator.
    async fn comment_on_problem_report(
        &self,
        ctx: &Context<'_>,
        id: ProblemReportId,
        body: String,
    ) -> async_graphql::Result<ProblemReportView> {
        let user = caller(ctx).await?;
        service(ctx)?
            .comment(&user, id, body)
            .await
            .map(ProblemReportView)
            .map_err(refused)
    }

    /// Mark a report dealt with, with an optional note its followers see.
    /// Administrators only.
    async fn resolve_problem_report(
        &self,
        ctx: &Context<'_>,
        id: ProblemReportId,
        note: Option<String>,
    ) -> async_graphql::Result<ProblemReportView> {
        access::require_admin(ctx)?;
        let user = caller(ctx).await?;
        service(ctx)?
            .resolve(&user, id, note)
            .await
            .map(ProblemReportView)
            .map_err(refused)
    }

    /// Open a resolved report again. Administrators only.
    async fn reopen_problem_report(
        &self,
        ctx: &Context<'_>,
        id: ProblemReportId,
        note: Option<String>,
    ) -> async_graphql::Result<ProblemReportView> {
        access::require_admin(ctx)?;
        let user = caller(ctx).await?;
        service(ctx)?
            .reopen(&user, id, note)
            .await
            .map(ProblemReportView)
            .map_err(refused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_tracks_are_names_and_the_plan_is_ids() {
        let playback = ReportPlayback::from(ProblemPlaybackInput {
            position_ms: Some(62_000),
            audio: Some("  English 5.1 ".into()),
            subtitles: Some("   ".into()),
            plan: Some(PlaybackPlanKind::Remux),
            reasons: vec![TranscodeReason::ContainerNotSupported],
        });
        assert_eq!(playback.audio.as_deref(), Some("English 5.1"));
        assert_eq!(playback.subtitles, None, "nothing showing is null");
        assert_eq!(playback.plan.as_deref(), Some("Remux"));
        assert_eq!(playback.reasons, ["ContainerNotSupported"]);
        let long = ReportPlayback::from(ProblemPlaybackInput {
            subtitles: Some("x".repeat(500)),
            ..Default::default()
        });
        assert_eq!(long.subtitles.map(|s| s.chars().count()), Some(200));
    }
}
