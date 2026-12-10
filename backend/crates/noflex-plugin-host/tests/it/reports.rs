// SPDX-License-Identifier: AGPL-3.0-only
//
// `ReportService` end to end: one open report per problem that later
// reporters join, who's told what in the bell, who may report and decide,
// and the `report-changed` events plugins granted the reporter receive.

use std::sync::Arc;

use noflex_core::{
    EditionId, LibraryId, MediaFileId, MetadataStatus, UserId, UserRole, WorkId,
    events::DomainEventBus, model::WorkKind,
};
use noflex_plugin_host::{
    EngineConfig, EventAudience, MetadataService, PluginGrant, PluginId, PluginRegistry,
    TaskOutcome, build_engine,
    catalog::Catalog,
    reports::{NewReport, ReportError, ReportService},
    requests::RequestService,
};
use noflex_storage::{
    Storage,
    domain::{Edition, Library, LibraryKind, MediaFile, User, Work},
    reports::{ProblemCategory, ReportEntryKind, ReportPlayback, ReportStatus},
    requests::{NotificationKind, RequestPolicyOverride},
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;

struct Harness {
    service: ReportService,
    storage: Arc<dyn Storage>,
    registry: Arc<PluginRegistry>,
    library: LibraryId,
    film: WorkId,
    edition: EditionId,
    file: MediaFileId,
    episode: WorkId,
    _dir: tempfile::TempDir,
}

fn work(library: LibraryId, kind: WorkKind, title: &str, parent: Option<WorkId>) -> Work {
    let now = OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind,
        parent_id: parent,
        library_id: library,
        title: title.into(),
        sort_title: title.to_lowercase(),
        year: (kind == WorkKind::Movie).then_some(2010),
        release_date: None,
        overview: None,
        external_ids: Vec::new(),
        index_number: match kind {
            WorkKind::Season => Some(1),
            WorkKind::Episode => Some(2),
            _ => None,
        },
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: Vec::new(),
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    }
}

async fn setup(notifier: bool) -> Option<Harness> {
    let notifier = match notifier {
        true => Some(crate::fixtures::wasm("notifier")?),
        false => None,
    };
    let dir = tempfile::tempdir().expect("dir");
    let store = TursoStore::open(dir.path().join("reports.db"))
        .await
        .expect("store");
    store.migrate().await.expect("migrate");
    let storage: Arc<dyn Storage> = Arc::new(store);
    let engine = build_engine(&EngineConfig::default()).expect("engine builds");
    let bus = DomainEventBus::new(256);
    let registry = Arc::new(
        PluginRegistry::new(engine)
            .expect("registry")
            .with_storage(storage.clone())
            .with_event_bus(bus.clone()),
    );
    if let Some(notifier) = notifier {
        registry
            .load_from(&notifier)
            .expect("load notifier fixture");
    }
    let library = Library {
        id: LibraryId::new(),
        name: "Films".into(),
        kind: LibraryKind::Movies,
        paths: vec![dir.path().to_string_lossy().into_owned()],
        ..Default::default()
    };
    storage.upsert_library(&library).await.expect("library");
    let film = work(library.id, WorkKind::Movie, "Sintel", None);
    let series = work(library.id, WorkKind::Series, "Caminandes", None);
    let season = work(library.id, WorkKind::Season, "Season 1", Some(series.id));
    let episode = work(
        library.id,
        WorkKind::Episode,
        "Gran Dillama",
        Some(season.id),
    );
    for w in [&film, &series, &season, &episode] {
        storage.upsert_work(w).await.expect("work");
    }
    let edition = storage
        .upsert_edition(&Edition {
            id: EditionId::new(),
            work_id: film.id,
            name: "Theatrical".into(),
            runtime_ms: Some(888_000),
            chapters: Vec::new(),
            chapters_source: noflex_storage::domain::ChaptersSource::File,
        })
        .await
        .expect("edition");
    let file = MediaFile {
        id: MediaFileId::new(),
        edition_id: edition,
        path: dir.path().join("Sintel.mkv").to_string_lossy().into_owned(),
        part_index: 0,
        size_bytes: 1024,
        mtime: OffsetDateTime::now_utc(),
        container: Some("matroska".into()),
        probe: serde_json::json!({}).into(),
        subtitle_tracks: Vec::new(),
    };
    storage.upsert_media_file(&file).await.expect("file");
    let metadata = Arc::new(MetadataService::new(registry.clone(), storage.clone()));
    let catalog = Arc::new(Catalog::new(metadata.clone()));
    let requests = Arc::new(RequestService::new(storage.clone(), metadata, catalog));
    let service = ReportService::new(storage.clone(), requests).with_events(bus);
    Some(Harness {
        service,
        storage,
        registry,
        library: library.id,
        film: film.id,
        edition,
        file: file.id,
        episode: episode.id,
        _dir: dir,
    })
}

impl Harness {
    async fn user(&self, name: &str, role: UserRole) -> User {
        let user = User {
            id: UserId::new(),
            username: name.into(),
            display_name: Some(format!("{name}'s name")),
            password_hash: String::new(),
            is_admin: role == UserRole::Admin,
            role,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        };
        self.storage.upsert_user(&user).await.expect("user");
        self.storage
            .grant_library_access(user.id, self.library)
            .await
            .expect("grant");
        user
    }

    fn report(&self, category: ProblemCategory, text: &str) -> NewReport {
        NewReport {
            work: self.film,
            edition: Some(self.edition),
            media_file: Some(self.file),
            category,
            description: Some(text.into()),
            playback: Some(ReportPlayback {
                position_ms: Some(62_000),
                audio: Some("English 5.1".into()),
                ..Default::default()
            }),
            client: Some("NoFlex Web".into()),
            device: Some("Firefox on Linux".into()),
        }
    }

    /// `user`'s notifications, oldest first.
    async fn told(&self, user: &User) -> Vec<(NotificationKind, String, Option<String>)> {
        let mut page = self
            .storage
            .list_notifications(user.id, false, 50, None)
            .await
            .expect("notifications")
            .items;
        page.reverse();
        page.into_iter()
            .map(|n| (n.kind, n.title, n.body))
            .collect()
    }

    /// The `report-changed` events the notifier fixture received.
    async fn announced(&self) -> Vec<String> {
        let plugin = self
            .registry
            .get_plugin(&PluginId("fixture-notifier".into()))
            .expect("notifier");
        let outcome = plugin
            .call_run_task("report".into(), None, None)
            .await
            .expect("report dispatch")
            .expect("report");
        let TaskOutcome::More(log) = outcome else {
            panic!("report always answers `more`");
        };
        log.lines()
            .filter_map(|l| l.split_once("|report-changed:").map(|(_, e)| e.to_owned()))
            .collect()
    }
}

#[tokio::test]
async fn a_second_report_of_a_problem_joins_the_first() {
    let Some(h) = setup(false).await else {
        return;
    };
    let admin = h.user("admin", UserRole::Admin).await;
    let first = h.user("first", UserRole::User).await;
    let second = h.user("second", UserRole::User).await;

    let (report, joined) = h
        .service
        .file(&first, h.report(ProblemCategory::Audio, "Out of sync"))
        .await
        .expect("file");
    assert!(!joined);
    assert_eq!(report.media_file_id, Some(h.file));
    assert!(
        report.file_signature.is_some(),
        "it keeps what the file was"
    );
    assert_eq!(
        h.told(&admin).await,
        [(
            NotificationKind::ReportCreated,
            "first's name reported a problem with Sintel (2010)".into(),
            Some("Audio · Out of sync".into())
        )]
    );

    let (same, joined) = h
        .service
        .file(&second, h.report(ProblemCategory::Audio, "Drifts later on"))
        .await
        .expect("join");
    assert!(joined);
    assert_eq!(
        same.id, report.id,
        "the open report is joined, not repeated"
    );
    assert_eq!(
        h.told(&first).await,
        [(
            NotificationKind::ReportCommented,
            "second's name is seeing this too: Sintel (2010)".into(),
            Some("Drifts later on".into())
        )],
        "the reporter hears what the joiner sees"
    );

    h.service
        .comment(&admin, report.id, "Which audio track?".into())
        .await
        .expect("comment");
    for follower in [&first, &second] {
        assert_eq!(
            h.told(follower).await.last().map(|n| n.0),
            Some(NotificationKind::ReportCommented),
            "everyone following hears an administrator's comment"
        );
    }
    let stranger = h.user("stranger", UserRole::User).await;
    assert!(matches!(
        h.service.comment(&stranger, report.id, "Me?".into()).await,
        Err(ReportError::NotFound)
    ));

    let resolved = h
        .service
        .resolve(&admin, report.id, Some("Remuxed the audio".into()))
        .await
        .expect("resolve");
    assert_eq!(resolved.status, ReportStatus::Resolved);
    assert_eq!(
        h.told(&second).await.last().cloned(),
        Some((
            NotificationKind::ReportResolved,
            "The problem with Sintel (2010) was resolved".into(),
            Some("Remuxed the audio".into())
        ))
    );
    assert!(
        !h.told(&admin)
            .await
            .iter()
            .any(|n| n.0 == NotificationKind::ReportResolved),
        "whoever resolves it isn't told they did"
    );

    let (fresh, joined) = h
        .service
        .file(&first, h.report(ProblemCategory::Audio, "Back again"))
        .await
        .expect("again");
    assert!(!joined, "once resolved, it's a new report");
    assert!(
        matches!(
            h.service.reopen(&admin, report.id, None).await,
            Err(ReportError::InvalidInput(_))
        ),
        "while a newer report of it is open, the old one stays resolved"
    );
    h.service
        .resolve(&admin, fresh.id, None)
        .await
        .expect("resolve");
    h.service
        .reopen(&admin, report.id, Some("Still drifting".into()))
        .await
        .expect("reopen");

    let thread = h.storage.report_entries(report.id).await.expect("thread");
    assert_eq!(
        thread.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            ReportEntryKind::Created,
            ReportEntryKind::Joined,
            ReportEntryKind::Commented,
            ReportEntryKind::Resolved,
            ReportEntryKind::Reopened,
        ]
    );
}

#[tokio::test]
async fn who_may_report_and_decide() {
    let Some(h) = setup(false).await else {
        return;
    };
    let viewer = h.user("viewer", UserRole::User).await;
    let guest = h.user("guest", UserRole::Guest).await;
    assert!(matches!(
        h.service
            .file(&guest, h.report(ProblemCategory::Video, "Blocky"))
            .await,
        Err(ReportError::NotAllowed(_))
    ));
    h.storage
        .set_user_request_policy(
            viewer.id,
            Some(&RequestPolicyOverride {
                report_problems: Some(false),
                ..Default::default()
            }),
        )
        .await
        .expect("policy");
    assert!(matches!(
        h.service
            .file(&viewer, h.report(ProblemCategory::Video, "Blocky"))
            .await,
        Err(ReportError::NotAllowed(_))
    ));
    h.storage
        .set_user_request_policy(viewer.id, None)
        .await
        .expect("policy");

    let mut wrong = h.report(ProblemCategory::Video, "Blocky");
    wrong.work = h.episode;
    assert!(
        matches!(
            h.service.file(&viewer, wrong).await,
            Err(ReportError::InvalidInput(_))
        ),
        "a file must be the reported work's"
    );
    let mut version = h.report(ProblemCategory::Video, "Blocky");
    version.work = h.episode;
    version.media_file = None;
    assert!(
        matches!(
            h.service.file(&viewer, version).await,
            Err(ReportError::InvalidInput(_))
        ),
        "so must a version"
    );
    let (report, _) = h
        .service
        .file(&viewer, h.report(ProblemCategory::Video, "Blocky"))
        .await
        .expect("file");
    assert!(matches!(
        h.service.resolve(&viewer, report.id, None).await,
        Err(ReportError::NotAllowed(_))
    ));
}

#[tokio::test]
async fn report_changes_reach_plugins_granted_the_reporter() {
    let Some(h) = setup(true).await else {
        eprintln!("skipping: could not build the notifier fixture");
        return;
    };
    let admin = h.user("admin", UserRole::Admin).await;
    let viewer = h.user("viewer", UserRole::User).await;
    let stranger = h.user("stranger", UserRole::User).await;
    h.registry
        .set_grant(
            &PluginId("fixture-notifier".into()),
            PluginGrant::UserEvents {
                topic: "report-changed".into(),
                users: EventAudience::Users(vec![viewer.id]),
            },
        )
        .await
        .expect("grant");

    let (theirs, _) = h
        .service
        .file(&stranger, h.report(ProblemCategory::Video, "Not theirs"))
        .await
        .expect("stranger's");
    let episode = NewReport {
        work: h.episode,
        edition: None,
        media_file: None,
        category: ProblemCategory::Metadata,
        description: Some("Wrong episode title".into()),
        playback: None,
        client: None,
        device: None,
    };
    let (report, _) = h.service.file(&viewer, episode).await.expect("report");
    h.service
        .comment(&admin, report.id, "Fixed the match".into())
        .await
        .expect("comment");
    h.service
        .resolve(&admin, report.id, None)
        .await
        .expect("resolve");

    let log = crate::dispatcher::poll_until("the report's changes", || async {
        let log = h.announced().await;
        (log.len() >= 3).then_some(log)
    })
    .await;
    let id = report.id.to_string();
    let (viewer_id, admin_id, library) = (
        viewer.id.to_string(),
        admin.id.to_string(),
        h.library.to_string(),
    );
    let title = "Caminandes · S1E2 · Gran Dillama";
    assert_eq!(
        log,
        [
            format!(
                "{id}:ReportAction::Created:ReportCategory::Metadata:{title}:-:{viewer_id}:{viewer_id}:{viewer_id}:{library}"
            ),
            format!(
                "{id}:ReportAction::Commented:ReportCategory::Metadata:{title}:-:{viewer_id}:{viewer_id}:{admin_id}:{library}"
            ),
            format!(
                "{id}:ReportAction::Resolved:ReportCategory::Metadata:{title}:-:{viewer_id}:{viewer_id}:{admin_id}:{library}"
            ),
        ],
        "once per change, only about the granted reporter"
    );
    assert!(
        !log.iter().any(|l| l.starts_with(&theirs.id.to_string())),
        "an ungranted reporter's report stays private"
    );
}
