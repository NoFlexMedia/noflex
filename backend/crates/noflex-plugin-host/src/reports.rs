// SPDX-License-Identifier: AGPL-3.0-only
//
// Viewers' reports of problems with what's in the library, and the thread
// administrators work through them in. A report names only NoFlex's own
// work, edition and file. Its bell notifications ring through the request
// service's, so a client follows one feed of notifications.

use std::sync::Arc;

use noflex_core::{
    DomainEventBus, EditionId, MediaFileId, NotificationId, ProblemReportId, UserId, WorkId,
    WorkKind,
    events::{DomainEvent, ReportAction, ReportChange},
};
use noflex_storage::{
    Storage, StorageError,
    domain::{User, Work},
    reports::{
        FiledReport, ProblemCategory, ProblemReport, ReportEntry, ReportEntryKind, ReportPlayback,
        ReportStatus, file_signature,
    },
    requests::{Notification, NotificationKind},
};
use time::OffsetDateTime;
use tokio::sync::{Mutex, broadcast};

use crate::{requests::RequestService, scrobbler::episode_place};

/// The longest description or comment kept, in characters.
const MAX_TEXT: usize = 2000;

/// Why a report couldn't be made or changed. Every message is written for
/// the viewer who tried.
#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    #[error("{0}")]
    NotAllowed(String),
    #[error("Report not found")]
    NotFound,
    #[error("{0}")]
    InvalidInput(String),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// What a viewer reports. The client and device come from their session.
#[derive(Debug, Clone)]
pub struct NewReport {
    pub work: WorkId,
    pub edition: Option<EditionId>,
    pub media_file: Option<MediaFileId>,
    pub category: ProblemCategory,
    pub description: Option<String>,
    pub playback: Option<ReportPlayback>,
    pub client: Option<String>,
    pub device: Option<String>,
}

pub struct ReportService {
    storage: Arc<dyn Storage>,
    requests: Arc<RequestService>,
    /// Serialises read-decide-write on reports: resolving, reopening.
    writes: Mutex<()>,
    changes: broadcast::Sender<ProblemReportId>,
    events: Option<DomainEventBus>,
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

/// Trimmed and capped; `None` when nothing's left.
fn text(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().chars().take(MAX_TEXT).collect::<String>())
        .filter(|s| !s.is_empty())
}

fn name(user: &User) -> &str {
    user.display_name.as_deref().unwrap_or(&user.username)
}

impl ReportService {
    pub fn new(storage: Arc<dyn Storage>, requests: Arc<RequestService>) -> Self {
        Self {
            storage,
            requests,
            writes: Mutex::new(()),
            changes: broadcast::channel(256).0,
            events: None,
        }
    }

    /// Announce every change on `bus` as `report-changed`, for plugins.
    #[must_use]
    pub fn with_events(mut self, bus: DomainEventBus) -> Self {
        self.events = Some(bus);
        self
    }

    /// Reports as they change.
    pub fn subscribe(&self) -> broadcast::Receiver<ProblemReportId> {
        self.changes.subscribe()
    }

    /// Whether `user` may report problems: their request policy says so,
    /// and they aren't a guest.
    ///
    /// # Errors
    /// Storage failing.
    pub async fn may_report(&self, user: &User) -> Result<bool, StorageError> {
        Ok(self.requests.policy_for(user).await?.report_problems)
    }

    /// Whether `user` may read `report`: an administrator, or its reporter
    /// or someone who joined it while they can still see its work.
    ///
    /// # Errors
    /// Storage failing.
    pub async fn can_see(&self, user: &User, report: &ProblemReport) -> Result<bool, StorageError> {
        if user.is_admin {
            return Ok(true);
        }
        let involved = report.reported_by == Some(user.id)
            || self
                .storage
                .report_watchers(report.id)
                .await?
                .contains(&user.id);
        Ok(involved
            && self
                .storage
                .user_can_access_work(user.id, report.work_id)
                .await?)
    }

    /// File a report, or join the open one of the same problem with the
    /// same work. Returns the report and whether it was joined.
    ///
    /// # Errors
    /// [`ReportError::NotAllowed`] unless the user may report problems;
    /// [`ReportError::InvalidInput`] for a work they can't see, a photo, or
    /// an edition or file that isn't the work's.
    pub async fn file(
        &self,
        user: &User,
        input: NewReport,
    ) -> Result<(ProblemReport, bool), ReportError> {
        if !self.may_report(user).await? {
            return Err(ReportError::NotAllowed(
                "You can’t report problems on this server".into(),
            ));
        }
        let missing = || ReportError::InvalidInput("That title isn’t in the library".into());
        let work = self
            .storage
            .get_work(input.work)
            .await?
            .ok_or_else(missing)?;
        if work.kind == WorkKind::Photo
            || !self.storage.user_can_access_work(user.id, work.id).await?
        {
            return Err(missing());
        }
        let edition = match input.edition {
            Some(id) => {
                let owner = self.storage.work_for_edition(id).await?;
                if owner.map(|w| w.id) != Some(work.id) {
                    return Err(ReportError::InvalidInput(
                        "That version isn’t this title’s".into(),
                    ));
                }
                Some(id)
            }
            None => None,
        };
        let file = match input.media_file {
            Some(id) => {
                let file = self
                    .storage
                    .media_file_by_id(id)
                    .await?
                    .filter(|f| edition.is_none_or(|e| f.edition_id == e))
                    .ok_or_else(|| {
                        ReportError::InvalidInput("That file isn’t this title’s".into())
                    })?;
                let owner = self.storage.work_for_edition(file.edition_id).await?;
                if owner.map(|w| w.id) != Some(work.id) {
                    return Err(ReportError::InvalidInput(
                        "That file isn’t this title’s".into(),
                    ));
                }
                Some(file)
            }
            None => None,
        };
        let at = now();
        let report = ProblemReport {
            id: ProblemReportId::new(),
            category: input.category,
            status: ReportStatus::Open,
            work_id: work.id,
            edition_id: edition.or(file.as_ref().map(|f| f.edition_id)),
            media_file_id: file.as_ref().map(|f| f.id),
            file_signature: file.as_ref().map(file_signature),
            reported_by: Some(user.id),
            description: text(input.description),
            playback: input.playback,
            client: input.client.filter(|c| !c.trim().is_empty()),
            device: input.device.filter(|d| !d.trim().is_empty()),
            created_at: at,
            updated_at: at,
            resolved_at: None,
            resolved_by: None,
            resolution_note: None,
        };
        let what = self.title(&work).await;
        let said = report.description.clone();
        match self.storage.file_problem_report(&report).await? {
            FiledReport::Created(report) => {
                self.announce(&report, &work, &what, ReportAction::Created, Some(user.id));
                let body = match &report.description {
                    Some(d) => format!("{} · {d}", report.category.label()),
                    None => report.category.label().to_string(),
                };
                let admins = self.admins_but(user.id).await;
                self.notify(
                    &admins,
                    &report,
                    NotificationKind::ReportCreated,
                    format!("{} reported a problem with {what}", name(user)),
                    Some(body),
                )
                .await;
                self.changed(report.id);
                Ok((report, false))
            }
            FiledReport::Joined {
                report: existing,
                added: true,
            } => {
                self.announce(&existing, &work, &what, ReportAction::Joined, Some(user.id));
                let mut told = self.admins_but(user.id).await;
                if said.is_some() {
                    told.extend(self.followers_but(&existing, user.id).await);
                }
                self.notify(
                    &dedup(told),
                    &existing,
                    NotificationKind::ReportCommented,
                    format!("{} is seeing this too: {what}", name(user)),
                    said,
                )
                .await;
                self.changed(existing.id);
                Ok((existing, true))
            }
            FiledReport::Joined {
                report: existing,
                added: false,
            } => {
                // Already theirs: what they say now goes in the thread.
                if let Some(body) = said {
                    self.post(user, &existing, &work, &what, body).await?;
                }
                Ok((existing, true))
            }
        }
    }

    /// Write in `id`'s thread, as anyone who can read it may.
    ///
    /// # Errors
    /// [`ReportError::NotFound`] for a report the user can't read;
    /// [`ReportError::InvalidInput`] for an empty comment.
    pub async fn comment(
        &self,
        user: &User,
        id: ProblemReportId,
        body: String,
    ) -> Result<ProblemReport, ReportError> {
        let body = text(Some(body))
            .ok_or_else(|| ReportError::InvalidInput("Write something first".into()))?;
        let report = self.visible(user, id).await?;
        let work = self.work(&report).await?;
        let what = self.title(&work).await;
        self.post(user, &report, &work, &what, body).await?;
        Ok(report)
    }

    /// Add `user`'s comment to `report`'s thread and tell everyone else
    /// following it.
    async fn post(
        &self,
        user: &User,
        report: &ProblemReport,
        work: &Work,
        what: &str,
        body: String,
    ) -> Result<(), ReportError> {
        self.storage
            .append_report_entry(&ReportEntry {
                report_id: report.id,
                at: now(),
                actor: Some(user.id),
                kind: ReportEntryKind::Commented,
                body: Some(body.clone()),
            })
            .await?;
        self.announce(report, work, what, ReportAction::Commented, Some(user.id));
        let mut told = self.admins_but(user.id).await;
        told.extend(self.followers_but(report, user.id).await);
        self.notify(
            &dedup(told),
            report,
            NotificationKind::ReportCommented,
            format!("{} wrote about {what}", name(user)),
            Some(body),
        )
        .await;
        self.changed(report.id);
        Ok(())
    }

    /// Mark a report dealt with, saying how. Its reporter and everyone who
    /// joined it are told.
    ///
    /// # Errors
    /// [`ReportError::NotAllowed`] unless `admin` is an administrator;
    /// [`ReportError::InvalidInput`] for a report already resolved.
    pub async fn resolve(
        &self,
        admin: &User,
        id: ProblemReportId,
        note: Option<String>,
    ) -> Result<ProblemReport, ReportError> {
        self.decide(admin, id, note, ReportStatus::Resolved).await
    }

    /// Open a resolved report again.
    ///
    /// # Errors
    /// [`ReportError::NotAllowed`] unless `admin` is an administrator;
    /// [`ReportError::InvalidInput`] for one that's open, or while another
    /// report of the same problem is.
    pub async fn reopen(
        &self,
        admin: &User,
        id: ProblemReportId,
        note: Option<String>,
    ) -> Result<ProblemReport, ReportError> {
        self.decide(admin, id, note, ReportStatus::Open).await
    }

    async fn decide(
        &self,
        admin: &User,
        id: ProblemReportId,
        note: Option<String>,
        to: ReportStatus,
    ) -> Result<ProblemReport, ReportError> {
        if !admin.is_admin {
            return Err(ReportError::NotAllowed(
                "Only an administrator can do that".into(),
            ));
        }
        let note = text(note);
        let _held = self.writes.lock().await;
        let mut report = self
            .storage
            .get_problem_report(id)
            .await?
            .ok_or(ReportError::NotFound)?;
        if report.status == to {
            return Err(ReportError::InvalidInput(match to {
                ReportStatus::Resolved => "It’s resolved already".into(),
                ReportStatus::Open => "It’s open already".into(),
            }));
        }
        let at = now();
        report.status = to;
        report.updated_at = at;
        let (kind, action, notification) = match to {
            ReportStatus::Resolved => {
                report.resolved_at = Some(at);
                report.resolved_by = Some(admin.id);
                report.resolution_note = note.clone();
                (
                    ReportEntryKind::Resolved,
                    ReportAction::Resolved,
                    NotificationKind::ReportResolved,
                )
            }
            ReportStatus::Open => {
                report.resolved_at = None;
                report.resolved_by = None;
                report.resolution_note = None;
                (
                    ReportEntryKind::Reopened,
                    ReportAction::Reopened,
                    NotificationKind::ReportReopened,
                )
            }
        };
        let entry = ReportEntry {
            report_id: id,
            at,
            actor: Some(admin.id),
            kind,
            body: note.clone(),
        };
        match self.storage.update_problem_report(&report, &entry).await {
            Ok(()) => {}
            Err(StorageError::Conflict(_)) => {
                return Err(ReportError::InvalidInput(
                    "Another report of this problem is open; add to that one instead".into(),
                ));
            }
            Err(e) => return Err(e.into()),
        }
        let work = self.work(&report).await?;
        let what = self.title(&work).await;
        self.announce(&report, &work, &what, action, Some(admin.id));
        let title = match to {
            ReportStatus::Resolved => format!("The problem with {what} was resolved"),
            ReportStatus::Open => format!("The problem with {what} was reopened"),
        };
        let told = self.followers_but(&report, admin.id).await;
        self.notify(&told, &report, notification, title, note).await;
        self.changed(id);
        Ok(report)
    }

    /// `id`, if `user` may read it.
    ///
    /// # Errors
    /// [`ReportError::NotFound`] otherwise.
    pub async fn visible(
        &self,
        user: &User,
        id: ProblemReportId,
    ) -> Result<ProblemReport, ReportError> {
        let report = self
            .storage
            .get_problem_report(id)
            .await?
            .ok_or(ReportError::NotFound)?;
        if self.can_see(user, &report).await? {
            Ok(report)
        } else {
            Err(ReportError::NotFound)
        }
    }

    /// A work's title as a viewer reads it: a film's with its year, an
    /// episode's with its series and number.
    pub async fn title(&self, work: &Work) -> String {
        if let Some((series, season, episode)) = episode_place(self.storage.as_ref(), work).await {
            let number = match (season, episode) {
                (Some(s), Some(e)) => Some(format!("S{s}E{e}")),
                (None, Some(e)) => Some(format!("E{e}")),
                _ => None,
            };
            return [series.map(|s| s.title), number, Some(work.title.clone())]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
        }
        match work.year {
            Some(year) => format!("{} ({year})", work.title),
            None => work.title.clone(),
        }
    }

    async fn work(&self, report: &ProblemReport) -> Result<Work, ReportError> {
        self.storage
            .get_work(report.work_id)
            .await?
            .ok_or(ReportError::NotFound)
    }

    /// Every administrator but `except`.
    async fn admins_but(&self, except: UserId) -> Vec<UserId> {
        match self.storage.list_users().await {
            Ok(users) => users
                .into_iter()
                .filter(|u| u.is_admin && u.id != except)
                .map(|u| u.id)
                .collect(),
            Err(error) => {
                tracing::warn!(%error, "reports: listing administrators failed");
                Vec::new()
            }
        }
    }

    /// The reporter and everyone who joined, but `except`.
    async fn followers_but(&self, report: &ProblemReport, except: UserId) -> Vec<UserId> {
        let mut users: Vec<UserId> = report.reported_by.into_iter().collect();
        match self.storage.report_watchers(report.id).await {
            Ok(watchers) => users.extend(watchers),
            Err(error) => {
                tracing::warn!(report = %report.id, %error, "reports: reading watchers failed");
            }
        }
        users.retain(|u| *u != except);
        users
    }

    async fn notify(
        &self,
        users: &[UserId],
        report: &ProblemReport,
        kind: NotificationKind,
        title: String,
        body: Option<String>,
    ) {
        for &user in users {
            let notification = Notification {
                id: NotificationId::new(),
                user_id: user,
                kind,
                title: title.clone(),
                body: body.clone(),
                request_id: None,
                report_id: Some(report.id),
                work_id: Some(report.work_id),
                created_at: now(),
                read_at: None,
            };
            match self.storage.insert_notification(&notification).await {
                Ok(()) => self.requests.notified(user),
                Err(error) => {
                    tracing::warn!(%user, report = %report.id, %error, "reports: notifying failed");
                }
            }
        }
    }

    /// Put a change on the domain bus as `report-changed`.
    fn announce(
        &self,
        report: &ProblemReport,
        work: &Work,
        title: &str,
        action: ReportAction,
        actor: Option<UserId>,
    ) {
        let Some(bus) = &self.events else {
            return;
        };
        bus.emit(DomainEvent::ReportChanged(Box::new(ReportChange {
            report: report.id,
            action,
            category: report.category.as_str(),
            work: work.id,
            kind: work.kind,
            library: work.library_id,
            edition: report.edition_id,
            media_file: report.media_file_id,
            title: title.to_string(),
            actor,
            reporter: report.reported_by,
        })));
    }

    fn changed(&self, id: ProblemReportId) {
        let _ = self.changes.send(id);
    }
}

fn dedup(mut users: Vec<UserId>) -> Vec<UserId> {
    let mut seen = std::collections::HashSet::new();
    users.retain(|u| seen.insert(*u));
    users
}
