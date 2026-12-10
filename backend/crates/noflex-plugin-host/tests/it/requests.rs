// SPDX-License-Identifier: AGPL-3.0-only
//
// `RequestService` end to end over the acquisition fixture: approval before
// anything reaches the service, one request per title that later askers
// join, idempotent submission, status synced from the service, availability
// decided by the library alone, quotas, cancelling that only ever stops the
// service, administrators' changes wherever a request is, and the
// `request-changed` events plugins receive.

use std::sync::Arc;

use noflex_core::{
    ExternalId, LibraryId, MetadataStatus, UserId, UserRole, WorkId, WorkKind,
    events::DomainEventBus,
};
use noflex_plugin_host::{
    EngineConfig, EventAudience, MetadataService, PluginGrant, PluginId, PluginRegistry,
    TaskOutcome, build_engine,
    catalog::Catalog,
    integration_hooks::{AcquisitionAnswer, AcquisitionOp},
    requests::{
        AcquisitionRoute, NewRequest, RequestChanges, RequestError, RequestPreferences,
        RequestService, RequestTarget,
    },
};
use noflex_storage::{
    Storage,
    domain::{Library, LibraryKind, User, Work},
    requests::{
        NotificationKind, OptionValue, RequestField, RequestOptions, RequestOrigin,
        RequestPolicyOverride, RequestQuality, RequestStatus, WatchlistItem,
    },
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;

const ACQUISITION: &str = "fixture-acquisition";

struct Harness {
    service: RequestService,
    storage: Arc<dyn Storage>,
    registry: Arc<PluginRegistry>,
    library: LibraryId,
    /// The standard connection, and the 4K one routes send 4K requests to.
    main: String,
    uhd: String,
    _dir: tempfile::TempDir,
}

fn user(name: &str, admin: bool) -> User {
    User {
        id: UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: String::new(),
        is_admin: admin,
        role: if admin {
            UserRole::Admin
        } else {
            UserRole::User
        },
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    }
}

fn film(tmdb: &str, title: &str) -> NewRequest {
    NewRequest {
        kind: Some(WorkKind::Movie),
        external_ids: vec![ExternalId {
            namespace: "tmdb".into(),
            value: tmdb.into(),
        }],
        title: title.into(),
        year: Some(1999),
        ..Default::default()
    }
}

async fn harness() -> Option<Harness> {
    setup(false).await
}

/// With `notifier`, the notifier fixture consumes `request-changed` too.
async fn setup(notifier: bool) -> Option<Harness> {
    let wasm = crate::fixtures::wasm("acquisition")?;
    let notifier = match notifier {
        true => Some(crate::fixtures::wasm("notifier")?),
        false => None,
    };
    let dir = tempfile::tempdir().expect("dir");
    let store = TursoStore::open(dir.path().join("requests.db"))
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
    registry.load_from(&wasm).expect("load acquisition fixture");
    if let Some(notifier) = notifier {
        registry
            .load_from(&notifier)
            .expect("load notifier fixture");
    }
    let mut ids = Vec::new();
    for (name, url) in [
        ("Main", "http://radarr.lan:7878"),
        ("UHD", "http://radarr4k.lan:7878"),
    ] {
        ids.push(
            registry
                .save_connection(
                    &PluginId(ACQUISITION.into()),
                    None,
                    name,
                    vec![("url".into(), Some(url.into()))],
                    "test",
                )
                .await
                .expect("connection"),
        );
    }
    let library = Library {
        id: LibraryId::new(),
        name: "Films".into(),
        kind: LibraryKind::Movies,
        paths: vec![dir.path().to_string_lossy().into_owned()],
        ..Default::default()
    };
    storage.upsert_library(&library).await.expect("library");
    let metadata = Arc::new(MetadataService::new(registry.clone(), storage.clone()));
    let catalog = Arc::new(Catalog::new(metadata.clone()));
    let service = RequestService::new(storage.clone(), metadata, catalog).with_events(bus);
    let (main, uhd) = (ids[0].clone(), ids[1].clone());
    service
        .save_routes(&[
            AcquisitionRoute {
                name: "4K".into(),
                quality: Some(RequestQuality::Uhd),
                plugin_id: ACQUISITION.into(),
                connection_id: uhd.clone(),
                ..Default::default()
            },
            AcquisitionRoute {
                name: "Everything else".into(),
                plugin_id: ACQUISITION.into(),
                connection_id: main.clone(),
                ..Default::default()
            },
        ])
        .await
        .expect("routes");
    Some(Harness {
        service,
        storage,
        registry,
        library: library.id,
        main,
        uhd,
        _dir: dir,
    })
}

impl Harness {
    async fn get(&self, id: noflex_core::MediaRequestId) -> noflex_storage::requests::MediaRequest {
        self.storage
            .get_media_request(id)
            .await
            .unwrap()
            .expect("request")
    }

    /// What the acquisition fixture was asked to cancel and update.
    async fn service_log(&self) -> Vec<String> {
        let plugin = self
            .registry
            .get_plugin(&PluginId(ACQUISITION.into()))
            .expect("fixture");
        match plugin
            .call_acquisition(
                self.main.clone(),
                AcquisitionOp::ListRequests { since: None },
            )
            .await
        {
            Ok(Ok(AcquisitionAnswer::Requests(list))) => {
                list.into_iter().map(|r| r.upstream_ref).collect()
            }
            other => panic!("list-requests failed: {other:?}"),
        }
    }

    /// The `request-changed` events the notifier fixture received.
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
            .filter_map(|l| l.split_once("|request-changed:").map(|(_, e)| e.to_owned()))
            .collect()
    }

    async fn user(&self, name: &str, admin: bool) -> User {
        let user = user(name, admin);
        self.storage.upsert_user(&user).await.expect("user");
        self.storage
            .grant_library_access(user.id, self.library)
            .await
            .expect("grant");
        user
    }

    /// Make every request due now, as the worker's clock would.
    async fn all_due(&self) {
        let page = self
            .storage
            .list_media_requests(&noflex_storage::requests::RequestFilter {
                limit: 100,
                ..Default::default()
            })
            .await
            .unwrap();
        for mut r in page.items {
            if r.next_sync_at.is_some() {
                r.next_sync_at = Some(OffsetDateTime::now_utc());
                self.storage.upsert_media_request(&r).await.unwrap();
            }
        }
    }

    async fn notifications(&self, user: UserId) -> Vec<NotificationKind> {
        self.storage
            .list_notifications(user, false, 50, None)
            .await
            .unwrap()
            .items
            .into_iter()
            .map(|n| n.kind)
            .collect()
    }

    async fn film_arrives(&self, tmdb: &str) -> WorkId {
        let now = OffsetDateTime::now_utc();
        let work = Work {
            id: WorkId::new(),
            kind: WorkKind::Movie,
            parent_id: None,
            library_id: self.library,
            title: "The Matrix".into(),
            sort_title: "matrix".into(),
            year: Some(1999),
            release_date: None,
            overview: None,
            external_ids: vec![ExternalId {
                namespace: "tmdb".into(),
                value: tmdb.into(),
            }],
            index_number: None,
            index_end: None,
            parent_index: None,
            metadata_status: MetadataStatus::Confirmed,
            tagline: None,
            original_title: None,
            community_rating: None,
            locked_fields: vec![],
            metadata_provider: None,
            scan_key: None,
            added_at: now,
            updated_at: now,
        };
        self.storage.upsert_work(&work).await.expect("work");
        work.id
    }
}

#[tokio::test]
async fn a_request_goes_from_asking_to_playing() {
    let Some(h) = harness().await else {
        eprintln!("skipping: could not build the acquisition fixture plugin");
        return;
    };
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let admin = h.user("admin", true).await;
    let viewer = h.user("viewer", false).await;
    let friend = h.user("friend", false).await;

    let (request, joined) = h
        .service
        .create(&viewer, film("movie/603", "The Matrix"))
        .await
        .expect("request");
    assert!(!joined);
    assert_eq!(
        request.status,
        RequestStatus::Pending,
        "waits for approval by default"
    );
    assert_eq!(
        h.notifications(admin.id).await,
        [NotificationKind::RequestPending],
        "administrators hear of it"
    );
    h.service.reconcile_due().await;
    assert_eq!(
        h.storage
            .get_media_request(request.id)
            .await
            .unwrap()
            .unwrap()
            .upstream_ref,
        None,
        "nothing reaches the service before approval"
    );

    let (same, joined) = h
        .service
        .create(&friend, film("movie/603", "The Matrix"))
        .await
        .expect("join");
    assert!(joined, "a second ask joins the first");
    assert_eq!(same.id, request.id);

    h.service
        .approve(&admin, request.id, None, Some("enjoy".into()))
        .await
        .expect("approve");
    h.service.reconcile_due().await;
    let submitted = h
        .storage
        .get_media_request(request.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(submitted.status, RequestStatus::Queued);
    assert_eq!(submitted.upstream_ref.as_deref(), Some("item/1"));
    assert_eq!(submitted.plugin_id.as_deref(), Some("fixture-acquisition"));

    h.all_due().await;
    h.service.reconcile_due().await;
    let downloading = h
        .storage
        .get_media_request(request.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(downloading.status, RequestStatus::Downloading);
    assert_eq!(downloading.progress, Some(0.5));

    h.all_due().await;
    h.service.reconcile_due().await;
    assert_eq!(
        h.storage
            .get_media_request(request.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        RequestStatus::Importing,
        "the service having it isn't the library playing it"
    );

    let work = h.film_arrives("movie/603").await;
    h.service.reconcile_library().await;
    let done = h
        .storage
        .get_media_request(request.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.status, RequestStatus::Available);
    assert_eq!(done.work_id, Some(work));
    for who in [viewer.id, friend.id] {
        assert!(
            h.notifications(who)
                .await
                .contains(&NotificationKind::RequestAvailable),
            "requester and joiner are told: {:?}",
            h.notifications(who).await
        );
    }
    let actions: Vec<String> = h
        .storage
        .request_events(request.id)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    for action in ["created", "joined", "approved", "submitted", "available"] {
        assert!(
            actions.iter().any(|a| a == action),
            "{action} is audited: {actions:?}"
        );
    }

    assert!(matches!(
        h.service
            .create(&viewer, film("movie/603", "The Matrix"))
            .await,
        Err(RequestError::AlreadyAvailable)
    ));
}

#[tokio::test]
async fn quotas_auto_approval_and_cancelling() {
    let Some(h) = harness().await else {
        eprintln!("skipping: could not build the acquisition fixture plugin");
        return;
    };
    let admin = h.user("admin", true).await;
    let viewer = h.user("viewer", false).await;
    h.storage
        .set_user_request_policy(
            viewer.id,
            Some(&RequestPolicyOverride {
                auto_approve_movies: Some(true),
                movie_quota: Some(1),
                ..Default::default()
            }),
        )
        .await
        .unwrap();

    let (first, _) = h
        .service
        .create(&viewer, film("movie/1", "First"))
        .await
        .expect("first");
    assert_eq!(
        first.status,
        RequestStatus::Approved,
        "auto-approved for them"
    );
    assert!(matches!(
        h.service.create(&viewer, film("movie/2", "Second")).await,
        Err(RequestError::QuotaReached { limit: 1, .. })
    ));
    assert!(
        h.service
            .create(&admin, film("movie/2", "Second"))
            .await
            .is_ok(),
        "administrators have no quota"
    );

    h.service.reconcile_due().await;
    let submitted = h
        .storage
        .get_media_request(first.id)
        .await
        .unwrap()
        .unwrap();
    assert!(submitted.upstream_ref.is_some());
    let cancelled = h.service.cancel(&viewer, first.id).await.expect("cancel");
    assert_eq!(cancelled.status, RequestStatus::Cancelled);
    assert!(matches!(
        h.service.cancel(&viewer, first.id).await,
        Err(RequestError::InvalidInput(_))
    ));

    let (refused, _) = h
        .service
        .create(&admin, film("movie/3", "Refuse"))
        .await
        .expect("request");
    h.service.reconcile_due().await;
    let failed = h
        .storage
        .get_media_request(refused.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        failed.status,
        RequestStatus::Failed,
        "a service that refuses fails it"
    );
    assert!(failed.message.is_some());
}

fn to(quality: RequestQuality) -> RequestChanges {
    RequestChanges {
        quality: Some(quality),
        ..Default::default()
    }
}

#[tokio::test]
async fn an_administrator_changes_a_request_wherever_it_is() {
    let Some(h) = harness().await else {
        eprintln!("skipping: could not build the acquisition fixture plugin");
        return;
    };
    let admin = h.user("admin", true).await;
    let viewer = h.user("viewer", false).await;
    let (request, _) = h
        .service
        .create(&viewer, film("movie/603", "The Matrix"))
        .await
        .expect("request");

    // Pending: only the request changes; approval still decides.
    let edited = h
        .service
        .update(
            &admin,
            request.id,
            to(RequestQuality::Uhd),
            Some("Better in 4K".into()),
        )
        .await
        .expect("edit");
    assert!(!edited.merged);
    assert_eq!(edited.request.status, RequestStatus::Pending);
    assert_eq!(edited.request.quality, RequestQuality::Uhd);
    assert_eq!(
        edited.request.decision_note.as_deref(),
        Some("Better in 4K")
    );
    let history = h.storage.request_events(request.id).await.unwrap();
    let edit = history
        .iter()
        .find(|e| e.action == "edited")
        .expect("audited");
    assert_eq!(edit.actor, Some(admin.id));
    assert_eq!(edit.changes[0].field, RequestField::Quality);
    assert_eq!(edit.changes[0].from.as_deref(), Some("Standard"));
    assert_eq!(edit.changes[0].to.as_deref(), Some("4K"));
    let told = h
        .storage
        .list_notifications(viewer.id, false, 10, None)
        .await
        .unwrap()
        .items;
    assert_eq!(told[0].kind, NotificationKind::RequestChanged);
    assert_eq!(
        told[0].body.as_deref(),
        Some("4K instead of Standard\nBetter in 4K")
    );
    h.service.reconcile_due().await;
    assert_eq!(h.get(request.id).await.upstream_ref, None, "still waits");

    // Approved, it goes where the routes send 4K.
    h.service
        .approve(&admin, request.id, None, None)
        .await
        .expect("approve");
    h.service.reconcile_due().await;
    let uhd = h.get(request.id).await;
    assert_eq!(uhd.connection_id.as_deref(), Some(h.uhd.as_str()));
    assert_eq!(uhd.upstream_ref.as_deref(), Some("item/1"));

    // Same service: changed there in place.
    let profile = RequestChanges {
        options: Some(RequestOptions {
            values: vec![OptionValue {
                key: "profile".into(),
                values: vec!["Ultra".into()],
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    h.all_due().await;
    h.service.reconcile_due().await;
    assert_eq!(h.get(request.id).await.status, RequestStatus::Downloading);
    let changed = h
        .service
        .update(&admin, request.id, profile, None)
        .await
        .expect("profile")
        .request;
    assert_eq!(
        changed.status,
        RequestStatus::Queued,
        "the service's answer"
    );
    assert_eq!(changed.upstream_ref.as_deref(), Some("item/1"));
    assert!(
        h.service_log()
            .await
            .contains(&"updated:item/1;seasons=;profile=Ultra".to_string()),
        "{:?}",
        h.service_log().await
    );

    // Another service: withdrawn from the old one, handed to the new one.
    let back = h
        .service
        .update(&admin, request.id, to(RequestQuality::Standard), None)
        .await
        .expect("standard")
        .request;
    assert_eq!(back.status, RequestStatus::Approved);
    assert_eq!(back.connection_id.as_deref(), Some(h.main.as_str()));
    assert_eq!(back.upstream_ref, None);
    assert_eq!(
        back.options.get("profile"),
        None,
        "the old server's profile is dropped"
    );
    assert!(
        h.service_log()
            .await
            .contains(&"cancelled:item/1".to_string())
    );
    h.service.reconcile_due().await;
    let moved = h.get(request.id).await;
    assert_eq!(moved.status, RequestStatus::Queued);
    assert_eq!(moved.upstream_ref.as_deref(), Some("item/2"));

    // Available: 4K of it sends it back through acquisition, as the
    // library's copy isn't 4K.
    h.film_arrives("movie/603").await;
    h.service.reconcile_library().await;
    assert_eq!(h.get(request.id).await.status, RequestStatus::Available);
    let upgraded = h
        .service
        .update(&admin, request.id, to(RequestQuality::Uhd), None)
        .await
        .expect("upgrade")
        .request;
    assert_eq!(upgraded.status, RequestStatus::Approved);
    assert_eq!(upgraded.connection_id.as_deref(), Some(h.uhd.as_str()));
    h.service.reconcile_due().await;
    assert_eq!(h.get(request.id).await.status, RequestStatus::Queued);
    assert_eq!(
        h.storage
            .count_user_requests(viewer.id, WorkKind::Movie, OffsetDateTime::UNIX_EPOCH)
            .await
            .unwrap(),
        1,
        "edits charge no quota"
    );

    // A service that refuses a change leaves the request as it was.
    let refused = h
        .service
        .update(
            &admin,
            request.id,
            RequestChanges {
                quality: Some(RequestQuality::Standard),
                target: Some(RequestTarget::Connection {
                    plugin_id: ACQUISITION.into(),
                    connection_id: h.uhd.clone(),
                }),
                ..Default::default()
            },
            None,
        )
        .await;
    assert!(matches!(refused, Err(RequestError::InvalidInput(_))));
    assert_eq!(h.get(request.id).await.quality, RequestQuality::Uhd);
}

#[tokio::test]
async fn a_change_that_duplicates_an_open_request_joins_it() {
    let Some(h) = harness().await else {
        eprintln!("skipping: could not build the acquisition fixture plugin");
        return;
    };
    let admin = h.user("admin", true).await;
    let viewer = h.user("viewer", false).await;
    let friend = h.user("friend", false).await;
    h.storage
        .set_user_request_policy(
            viewer.id,
            Some(&RequestPolicyOverride {
                request_uhd: Some(true),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let (standard, _) = h
        .service
        .create(&friend, film("movie/7", "Se7en"))
        .await
        .expect("standard");
    let (uhd, joined) = h
        .service
        .create(
            &viewer,
            NewRequest {
                quality: RequestQuality::Uhd,
                ..film("movie/7", "Se7en")
            },
        )
        .await
        .expect("4K");
    assert!(!joined, "another quality is another request");

    let update = h
        .service
        .update(&admin, uhd.id, to(RequestQuality::Standard), None)
        .await
        .expect("merge");
    assert!(update.merged);
    assert_eq!(update.request.id, standard.id);
    assert_eq!(
        h.storage.request_watchers(standard.id).await.unwrap(),
        vec![viewer.id]
    );
    let closed = h.get(uhd.id).await;
    assert_eq!(closed.status, RequestStatus::Cancelled);
    assert_eq!(closed.quality, RequestQuality::Uhd, "it closes as it was");
    assert!(
        h.notifications(viewer.id)
            .await
            .contains(&NotificationKind::RequestChanged)
    );

    // Reopening a request the same way joins the open one too.
    h.service
        .reject(&admin, standard.id, None)
        .await
        .expect("reject");
    let (again, _) = h
        .service
        .create(&admin, film("movie/7", "Se7en"))
        .await
        .expect("again");
    let reopened = h
        .service
        .approve(&admin, standard.id, None, None)
        .await
        .expect("reopen");
    assert_eq!(reopened.id, again.id);
    assert!(
        h.storage
            .request_watchers(again.id)
            .await
            .unwrap()
            .contains(&friend.id)
    );
}

#[tokio::test]
async fn rejected_requests_reopen_with_the_change_and_seasons_move() {
    let Some(h) = harness().await else {
        eprintln!("skipping: could not build the acquisition fixture plugin");
        return;
    };
    let admin = h.user("admin", true).await;
    let viewer = h.user("viewer", false).await;
    let series = NewRequest {
        kind: Some(WorkKind::Series),
        external_ids: vec![ExternalId {
            namespace: "tmdb".into(),
            value: "tv/1399".into(),
        }],
        title: "Game of Thrones".into(),
        seasons: vec![1],
        ..Default::default()
    };
    let (request, _) = h.service.create(&viewer, series).await.expect("request");
    h.service
        .reject(&admin, request.id, Some("Not now".into()))
        .await
        .expect("reject");
    let seasons = |s: &[u32]| RequestChanges {
        seasons: Some(s.to_vec()),
        ..Default::default()
    };
    let still = h
        .service
        .update(&admin, request.id, seasons(&[1, 2]), None)
        .await
        .expect("edit")
        .request;
    assert_eq!(
        still.status,
        RequestStatus::Rejected,
        "closed until approved"
    );
    let reopened = h
        .service
        .approve(
            &admin,
            request.id,
            Some(seasons(&[2, 1, 2])),
            Some("Go".into()),
        )
        .await
        .expect("reopen");
    assert_eq!(reopened.status, RequestStatus::Approved);
    assert_eq!(reopened.seasons, vec![1, 2]);
    h.service.reconcile_due().await;
    assert_eq!(h.get(request.id).await.status, RequestStatus::Queued);

    let narrowed = h
        .service
        .update(&admin, request.id, seasons(&[2]), None)
        .await
        .expect("narrow")
        .request;
    assert_eq!(narrowed.seasons, vec![2]);
    assert!(
        h.service_log()
            .await
            .contains(&"updated:item/1;seasons=2;profile=".to_string())
    );
    assert!(matches!(
        h.service
            .update(
                &admin,
                h.service
                    .create(&admin, film("movie/9", "Heat"))
                    .await
                    .unwrap()
                    .0
                    .id,
                seasons(&[1]),
                None,
            )
            .await,
        Err(RequestError::InvalidInput(_))
    ));
}

#[tokio::test]
async fn request_changes_reach_plugins_granted_the_requester() {
    let Some(h) = setup(true).await else {
        eprintln!("skipping: could not build the fixture plugins");
        return;
    };
    let admin = h.user("admin", true).await;
    let viewer = h.user("viewer", false).await;
    let stranger = h.user("stranger", false).await;
    h.registry
        .set_grant(
            &PluginId("fixture-notifier".into()),
            PluginGrant::UserEvents {
                topic: "request-changed".into(),
                users: EventAudience::Users(vec![viewer.id]),
            },
        )
        .await
        .expect("grant");

    let (theirs, _) = h
        .service
        .create(&stranger, film("movie/1", "Not theirs"))
        .await
        .expect("stranger's");
    let (request, _) = h
        .service
        .create(&viewer, film("movie/603", "The Matrix"))
        .await
        .expect("request");
    h.service
        .update(&admin, request.id, to(RequestQuality::Uhd), None)
        .await
        .expect("edit");
    h.service
        .approve(&admin, request.id, None, None)
        .await
        .expect("approve");
    h.service.reconcile_due().await;
    h.all_due().await;
    h.service.reconcile_due().await;

    let log = crate::dispatcher::poll_until("the request's transitions", || async {
        let log = h.announced().await;
        (log.len() >= 5).then_some(log)
    })
    .await;
    let id = request.id.to_string();
    let viewer_id = viewer.id.to_string();
    let admin_id = admin.id.to_string();
    assert_eq!(
        log,
        [
            format!(
                "{id}:RequestAction::Created:The Matrix:RequestStatus::Pending:false:{viewer_id}:{viewer_id}:{viewer_id}:-"
            ),
            format!(
                "{id}:RequestAction::Edited:The Matrix:RequestStatus::Pending:true:{viewer_id}:{viewer_id}:{admin_id}:Quality: Standard → 4K"
            ),
            format!(
                "{id}:RequestAction::Approved:The Matrix:RequestStatus::Approved:true:{viewer_id}:{viewer_id}:{admin_id}:-"
            ),
            format!(
                "{id}:RequestAction::StatusChanged:The Matrix:RequestStatus::Queued:true:{viewer_id}:{viewer_id}:-:-"
            ),
            format!(
                "{id}:RequestAction::StatusChanged:The Matrix:RequestStatus::Downloading:true:{viewer_id}:{viewer_id}:-:-"
            ),
        ],
        "once per transition, only about the granted requester"
    );
    h.all_due().await;
    h.service.reconcile_due().await;
    let log = crate::dispatcher::poll_until("importing", || async {
        let log = h.announced().await;
        (log.len() >= 6).then_some(log)
    })
    .await;
    assert!(
        !log.iter().any(|l| l.starts_with(&theirs.id.to_string())),
        "an ungranted requester's request stays private: {log:?}"
    );

    // Made on the viewer's behalf: the administrator acts, the viewer asked.
    let (made, _) = h
        .service
        .create_for(&admin, &viewer, film("movie/27205", "Inception"))
        .await
        .expect("on their behalf");
    let made_id = made.id.to_string();
    let log = crate::dispatcher::poll_until("the request made for them", || async {
        let log = h.announced().await;
        log.iter().find(|l| l.starts_with(&made_id)).cloned()
    })
    .await;
    assert_eq!(
        log,
        format!(
            "{made_id}:RequestAction::Created:Inception:RequestStatus::Approved:false:{viewer_id}:{viewer_id}:{admin_id}:-"
        )
    );
}

fn listed(user: UserId, tmdb: &str, title: &str) -> WatchlistItem {
    let external_ids = vec![ExternalId {
        namespace: "tmdb".into(),
        value: tmdb.into(),
    }];
    WatchlistItem {
        user_id: user,
        key: format!("item-{tmdb}"),
        kind: WorkKind::Movie,
        title: title.into(),
        year: Some(1999),
        external_ids,
        poster: None,
        added_at: OffsetDateTime::now_utc(),
    }
}

#[tokio::test]
async fn a_watchlist_requests_what_its_owner_lets_it() {
    let Some(h) = harness().await else {
        eprintln!("skipping: could not build the acquisition fixture plugin");
        return;
    };
    let viewer = h.user("viewer", false).await;
    let friend = h.user("friend", false).await;
    let open = |user: UserId, tmdb: &'static str| {
        let storage = h.storage.clone();
        async move {
            storage
                .open_media_requests(WorkKind::Movie, &[ExternalId::new("tmdb", tmdb)])
                .await
                .unwrap()
                .into_iter()
                .find(|r| r.requested_by == Some(user))
        }
    };

    // Opted in, but the policy doesn't allow it: nothing.
    h.service
        .set_preferences(viewer.id, RequestPreferences { watchlist: true })
        .await
        .unwrap();
    h.service
        .watchlist_added(&viewer, &listed(viewer.id, "movie/603", "The Matrix"))
        .await;
    assert!(open(viewer.id, "movie/603").await.is_none());

    h.storage
        .set_user_request_policy(
            viewer.id,
            Some(&RequestPolicyOverride {
                auto_request_watchlist: Some(true),
                movie_quota: Some(1),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    h.service
        .watchlist_added(&viewer, &listed(viewer.id, "movie/603", "The Matrix"))
        .await;
    let made = open(viewer.id, "movie/603").await.expect("requested");
    assert_eq!(made.origin, RequestOrigin::Watchlist);
    assert_eq!(
        made.status,
        RequestStatus::Pending,
        "approval still decides"
    );

    // Over quota: no request, and a quiet word why.
    h.service
        .watchlist_added(&viewer, &listed(viewer.id, "movie/604", "Heat"))
        .await;
    assert!(open(viewer.id, "movie/604").await.is_none());
    let told = h
        .storage
        .list_notifications(viewer.id, false, 10, None)
        .await
        .unwrap()
        .items;
    assert_eq!(told[0].kind, NotificationKind::WatchlistNotRequested);
    assert_eq!(told[0].title, "Heat (1999) wasn’t requested");
    assert!(told[0].body.as_deref().is_some_and(|b| b.contains("limit")));

    // Taking it off withdraws what the watchlist made, while it's only theirs.
    let item = listed(viewer.id, "movie/603", "The Matrix");
    h.service.watchlist_removed(&viewer, &item).await;
    assert_eq!(h.get(made.id).await.status, RequestStatus::Cancelled);

    h.service
        .watchlist_added(&viewer, &listed(viewer.id, "movie/603", "The Matrix"))
        .await;
    let again = open(viewer.id, "movie/603").await.expect("requested again");
    let (joined, was_joined) = h
        .service
        .create(&friend, film("movie/603", "The Matrix"))
        .await
        .unwrap();
    assert!(was_joined);
    assert_eq!(joined.id, again.id);
    h.service.watchlist_removed(&viewer, &item).await;
    assert_eq!(
        h.get(again.id).await.status,
        RequestStatus::Pending,
        "someone else wants it too"
    );
}

#[tokio::test]
async fn an_administrator_requests_for_someone_else() {
    let Some(h) = harness().await else {
        eprintln!("skipping: could not build the acquisition fixture plugin");
        return;
    };
    let admin = h.user("admin", true).await;
    let viewer = h.user("viewer", false).await;
    h.storage
        .set_user_request_policy(
            viewer.id,
            Some(&RequestPolicyOverride {
                movie_quota: Some(1),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    assert!(matches!(
        h.service
            .create_for(&viewer, &admin, film("movie/1", "Alien"))
            .await,
        Err(RequestError::NotAllowed(_))
    ));
    let (request, _) = h
        .service
        .create_for(&admin, &viewer, film("movie/603", "The Matrix"))
        .await
        .expect("on their behalf");
    assert_eq!(request.requested_by, Some(viewer.id));
    assert_eq!(request.made_by, Some(admin.id));
    assert_eq!(
        request.status,
        RequestStatus::Approved,
        "as the admin's own"
    );
    let created = &h.storage.request_events(request.id).await.unwrap()[0];
    assert_eq!(
        (created.action.as_str(), created.actor),
        ("created", Some(admin.id))
    );
    assert_eq!(
        h.notifications(viewer.id).await,
        [NotificationKind::RequestApproved],
        "the requester hears of it"
    );
    assert!(
        h.service
            .create(&viewer, film("movie/2", "Heat"))
            .await
            .is_ok(),
        "it charged none of their quota"
    );
}

fn series(tmdb: &str, seasons: &[u32], monitor_future: bool) -> NewRequest {
    NewRequest {
        kind: Some(WorkKind::Series),
        external_ids: vec![ExternalId {
            namespace: "tmdb".into(),
            value: tmdb.into(),
        }],
        title: "Ozark".into(),
        seasons: seasons.to_vec(),
        monitor_future,
        ..Default::default()
    }
}

#[tokio::test]
async fn asking_for_more_widens_the_open_request() {
    let Some(h) = harness().await else {
        eprintln!("skipping: could not build the acquisition fixture plugin");
        return;
    };
    let admin = h.user("admin", true).await;
    let viewer = h.user("viewer", false).await;
    let friend = h.user("friend", false).await;
    let third = h.user("third", false).await;

    // Pending: widened in place to what both want, still to be decided.
    let (first, _) = h
        .service
        .create(&friend, series("tv/1", &[1, 2, 3], false))
        .await
        .expect("seasons 1 to 3");
    assert_eq!(first.status, RequestStatus::Pending);
    let (widened, joined) = h
        .service
        .create(&viewer, series("tv/1", &[], true))
        .await
        .expect("all seasons and those to come");
    assert!(joined, "one request per title");
    assert_eq!(widened.id, first.id);
    assert_eq!(widened.seasons, Vec::<u32>::new(), "the whole series");
    assert!(widened.monitor_future);
    assert_eq!(
        widened.status,
        RequestStatus::Pending,
        "the union waits for approval"
    );
    assert_eq!(widened.requested_by, Some(friend.id), "still theirs");
    assert_eq!(
        h.storage.request_watchers(first.id).await.unwrap(),
        vec![viewer.id]
    );
    let history = h.storage.request_events(first.id).await.unwrap();
    let edit = history
        .iter()
        .find(|e| e.action == "edited")
        .expect("audited");
    assert_eq!(edit.actor, Some(viewer.id));
    assert!(
        history
            .iter()
            .any(|e| e.action == "joined" && e.actor == Some(viewer.id))
    );
    let told = h
        .storage
        .list_notifications(friend.id, false, 10, None)
        .await
        .unwrap()
        .items;
    assert_eq!(told[0].kind, NotificationKind::RequestChanged);
    assert_eq!(
        told[0].body.as_deref(),
        Some("All seasons instead of Seasons 1, 2, 3 · Seasons still to come too")
    );
    assert!(
        h.notifications(viewer.id).await.is_empty(),
        "the asker isn't told of their own ask"
    );

    // Asking for a part of it joins it as it is.
    let (same, joined) = h
        .service
        .create(&third, series("tv/1", &[2], false))
        .await
        .expect("season 2");
    assert!(joined);
    assert_eq!(same.id, first.id);
    assert_eq!(h.get(first.id).await.seasons, Vec::<u32>::new());
    assert_eq!(
        h.storage
            .request_events(first.id)
            .await
            .unwrap()
            .iter()
            .filter(|e| e.action == "edited")
            .count(),
        1,
        "nothing more to ask for"
    );

    // Approved already, by an administrator: someone whose requests are
    // approved as they're made widens it, and the service is told.
    h.storage
        .set_user_request_policy(
            third.id,
            Some(&RequestPolicyOverride {
                auto_approve_series: Some(true),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let (approved, _) = h
        .service
        .create(&admin, series("tv/2", &[1, 2, 3], false))
        .await
        .expect("admin's");
    assert_eq!(approved.status, RequestStatus::Approved);
    h.service.reconcile_due().await;
    let sent = h.get(approved.id).await;
    let upstream = sent.upstream_ref.clone().expect("with the service");
    let (grown, joined) = h
        .service
        .create(&third, series("tv/2", &[], true))
        .await
        .expect("widen");
    assert!(joined);
    assert_eq!(grown.id, approved.id);
    assert_eq!(grown.seasons, Vec::<u32>::new());
    assert!(grown.monitor_future);
    assert_eq!(grown.upstream_ref.as_deref(), Some(upstream.as_str()));
    assert!(
        h.service_log()
            .await
            .iter()
            .any(|e| e.starts_with(&format!("updated:{upstream};seasons=;"))),
        "{:?}",
        h.service_log().await
    );

    // Approved, and this viewer's requests need approving: what they add
    // waits in a request of their own, and approving it widens the open
    // one and folds it in.
    let (admins, _) = h
        .service
        .create(&admin, series("tv/3", &[1, 2, 3], false))
        .await
        .expect("admin's");
    h.service.reconcile_due().await;
    let (own, joined) = h
        .service
        .create(&viewer, series("tv/3", &[], true))
        .await
        .expect("their own");
    assert!(!joined, "adding to an approved request needs approval");
    assert_ne!(own.id, admins.id);
    assert_eq!(own.status, RequestStatus::Pending);
    assert_eq!(
        h.get(admins.id).await.seasons,
        vec![1, 2, 3],
        "untouched until approved"
    );
    let folded = h
        .service
        .approve(&admin, own.id, None, Some("Go ahead".into()))
        .await
        .expect("approve");
    assert_eq!(folded.id, admins.id, "one acquisition of the title");
    assert_eq!(folded.seasons, Vec::<u32>::new());
    assert!(folded.monitor_future);
    assert_ne!(folded.status, RequestStatus::Pending);
    assert_eq!(h.get(own.id).await.status, RequestStatus::Cancelled);
    assert_eq!(
        h.storage.request_watchers(admins.id).await.unwrap(),
        vec![viewer.id]
    );
    assert!(
        h.storage
            .request_events(own.id)
            .await
            .unwrap()
            .iter()
            .any(|e| e.action == "merged")
    );
}

#[tokio::test]
async fn a_part_never_absorbs_the_whole() {
    let Some(h) = harness().await else {
        eprintln!("skipping: could not build the acquisition fixture plugin");
        return;
    };
    let admin = h.user("admin", true).await;
    let viewer = h.user("viewer", false).await;
    h.storage
        .set_user_request_policy(
            viewer.id,
            Some(&RequestPolicyOverride {
                request_uhd: Some(true),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    let (part, _) = h
        .service
        .create(&admin, series("tv/4", &[1], false))
        .await
        .expect("season 1");
    let (whole, joined) = h
        .service
        .create(
            &viewer,
            NewRequest {
                quality: RequestQuality::Uhd,
                ..series("tv/4", &[], false)
            },
        )
        .await
        .expect("the whole series in 4K");
    assert!(!joined, "another quality is another request");
    let update = h
        .service
        .update(&admin, whole.id, to(RequestQuality::Standard), None)
        .await
        .expect("edit");
    assert!(
        !update.merged,
        "season 1 alone would lose the rest of the series"
    );
    assert_eq!(update.request.id, whole.id);
    assert_eq!(update.request.seasons, Vec::<u32>::new());
    assert_eq!(h.get(part.id).await.seasons, vec![1]);
}
