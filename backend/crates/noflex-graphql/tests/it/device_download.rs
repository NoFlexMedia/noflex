// SPDX-License-Identifier: AGPL-3.0-only
//
// `deviceDownload` hands out a token-bearing URL for a file the caller names,
// so it's the access checks that matter: the device and the title must both be
// the caller's to use.

use std::sync::Arc;

use async_graphql::{Json, Request};
use noflex_auth::Principal;
use noflex_core::{
    DeviceId, EditionId, LibraryId, MediaFileId, MediaRequestId, MetadataStatus, PlayTarget, TagId,
    TagTarget, UserId, WorkId, WorkKind,
};
use noflex_graphql::{
    PlaybackSession, PlaybackSessionService, SchemaContext, SmartDownloadFile, build_schema,
};
use noflex_storage::{
    RequestUser, Storage,
    domain::{Device, Edition, Library, LibraryKind, MediaFile, Tag, User, UserRestrictions, Work},
    requests::{MediaRequest, RequestEvent, RequestOrigin, RequestStatus},
};
use noflex_storage_turso::TursoStore;
use noflex_transcoder::ClientCapabilities;
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};

enum Files {
    Ready,
    Unready(MediaFileId),
    NoneReady,
}

#[async_trait::async_trait]
impl PlaybackSessionService for Files {
    async fn start(
        &self,
        _: UserId,
        _: Option<noflex_core::SessionId>,
        _: noflex_graphql::PlaybackStart,
    ) -> Result<PlaybackSession, noflex_graphql::PlaybackError> {
        Err(noflex_graphql::PlaybackError::Internal(anyhow::anyhow!(
            "unused"
        )))
    }

    async fn stop(&self, _: UserId, _: &str) -> Result<(), noflex_graphql::PlaybackError> {
        Ok(())
    }

    async fn active_streams(
        &self,
    ) -> Result<Vec<noflex_graphql::ActiveStreamRecord>, noflex_graphql::PlaybackError> {
        Ok(Vec::new())
    }

    async fn smart_download(
        &self,
        _: UserId,
        _: Option<noflex_core::SessionId>,
        media: &MediaFile,
        _: &ClientCapabilities,
    ) -> Result<Option<SmartDownloadFile>, noflex_graphql::PlaybackError> {
        let ready = match self {
            Self::Ready => true,
            Self::Unready(id) => *id != media.id,
            Self::NoneReady => false,
        };
        Ok(ready.then(|| SmartDownloadFile {
            url: format!("/stream/{}/file?token=t", media.id),
            size_bytes: media.size_bytes,
            optimized: false,
            subtitles: Vec::new(),
        }))
    }
}

struct Fixture {
    storage: Arc<dyn Storage>,
    viewer: User,
    stranger: User,
    device: DeviceId,
    media: MediaFileId,
    library: LibraryId,
}

fn user(name: &str, now: OffsetDateTime) -> User {
    User {
        id: UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: String::new(),
        is_admin: false,
        role: noflex_core::UserRole::User,
        created_at: now,
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    }
}

fn work(library_id: LibraryId, title: &str) -> Work {
    let now = OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind: WorkKind::Movie,
        parent_id: None,
        library_id,
        title: title.into(),
        sort_title: title.to_lowercase(),
        year: None,
        release_date: None,
        overview: None,
        external_ids: vec![],
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: vec![],
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    }
}

async fn film(
    storage: &dyn Storage,
    library_id: LibraryId,
    title: &str,
    sizes: &[u64],
) -> (WorkId, Vec<MediaFileId>) {
    let work = work(library_id, title);
    storage.upsert_work(&work).await.expect("work");
    let parts = add_parts(storage, &work, sizes).await;
    (work.id, parts)
}

async fn add_parts(storage: &dyn Storage, work: &Work, sizes: &[u64]) -> Vec<MediaFileId> {
    let edition = Edition {
        chapters_source: Default::default(),
        id: EditionId::new(),
        work_id: work.id,
        name: "Theatrical".into(),
        runtime_ms: None,
        chapters: vec![],
    };
    storage.upsert_edition(&edition).await.expect("edition");
    let mut parts = Vec::new();
    for (index, &size_bytes) in sizes.iter().enumerate() {
        let media = MediaFile {
            id: MediaFileId::new(),
            edition_id: edition.id,
            path: format!("/srv/films/{}-{index}.mkv", work.id),
            part_index: index as u32,
            size_bytes,
            mtime: work.added_at,
            container: Some("matroska".into()),
            probe: Json(json!({})),
            subtitle_tracks: vec![],
        };
        storage.upsert_media_file(&media).await.expect("media");
        parts.push(media.id);
    }
    parts
}

async fn fixture() -> Fixture {
    let store = TursoStore::open_temp().await.expect("store");
    store.migrate().await.expect("migrate");
    let storage: Arc<dyn Storage> = Arc::new(store);
    let now = OffsetDateTime::now_utc();
    let viewer = user("viewer", now);
    let stranger = user("stranger", now);
    storage.upsert_user(&viewer).await.expect("viewer");
    storage.upsert_user(&stranger).await.expect("stranger");
    let library = Library {
        id: LibraryId::new(),
        name: "Films".into(),
        kind: LibraryKind::Movies,
        paths: vec!["/srv/films".into()],
        ..Default::default()
    };
    storage.upsert_library(&library).await.expect("library");
    let (_, parts) = film(storage.as_ref(), library.id, "Film", &[1_000]).await;
    storage
        .grant_library_access(viewer.id, library.id)
        .await
        .expect("grant");
    let device = register_device(storage.as_ref(), &viewer).await;
    Fixture {
        storage,
        viewer,
        stranger,
        device,
        media: parts[0],
        library: library.id,
    }
}

async fn register_device(storage: &dyn Storage, viewer: &User) -> DeviceId {
    let device = DeviceId::new();
    let now = OffsetDateTime::now_utc();
    storage
        .upsert_device(&Device {
            id: device,
            user_id: viewer.id,
            name: "Phone".into(),
            client: None,
            capabilities: Json(serde_json::to_value(ClientCapabilities::web()).expect("caps")),
            smart_transcode: false,
            max_bitrate_bps: None,
            allowed_video_codecs: vec![],
            smart_downloads: false,
            download_budget_bytes: None,
            downloads_wifi_only: true,
            created_at: now,
            last_seen_at: now,
        })
        .await
        .expect("device");
    device
}

fn request(fixture: &Fixture, as_user: &User, device: DeviceId) -> Request {
    let query = format!(
        r#"{{ deviceDownload(deviceId: "{device}", mediaFileId: "{}") {{ url sizeBytes partIndex work {{ title }} }} }}"#,
        fixture.media
    );
    viewer_request(query, as_user)
}

fn viewer_request(query: String, as_user: &User) -> Request {
    Request::new(query)
        .data(Principal {
            user_id: as_user.id,
            is_admin: false,
            session_id: None,
        })
        .data(RequestUser {
            user_id: as_user.id,
            is_admin: false,
        })
}

fn schema(fixture: &Fixture, files: Files) -> noflex_graphql::NoflexSchema {
    build_schema(SchemaContext {
        storage: Some(fixture.storage.clone()),
        playback_sessions: Some(Arc::new(files)),
        ..Default::default()
    })
}

#[tokio::test]
async fn answers_with_smart_downloads_off_and_null_when_nothing_is_ready() {
    let fixture = fixture().await;
    let resp = schema(&fixture, Files::Ready)
        .execute(request(&fixture, &fixture.viewer, fixture.device))
        .await;
    assert!(resp.errors.is_empty(), "{:?}", resp.errors);
    let data = resp.data.into_json().expect("json");
    assert_eq!(data["deviceDownload"]["work"]["title"], "Film");
    assert_eq!(data["deviceDownload"]["sizeBytes"], 1_000);

    let resp = schema(&fixture, Files::NoneReady)
        .execute(request(&fixture, &fixture.viewer, fixture.device))
        .await;
    assert!(resp.errors.is_empty(), "{:?}", resp.errors);
    assert!(resp.data.into_json().expect("json")["deviceDownload"].is_null());
}

#[tokio::test]
async fn smart_downloads_take_all_parts_or_leave_room_for_the_next_title() {
    let fixture = fixture().await;
    let (multipart, parts) = film(
        fixture.storage.as_ref(),
        fixture.library,
        "Multipart",
        &[750, 750],
    )
    .await;
    fixture
        .storage
        .record_playback_progress(fixture.viewer.id, PlayTarget::Work(multipart), 100_000)
        .await
        .expect("progress");
    let mut device = fixture
        .storage
        .get_device(fixture.device)
        .await
        .expect("get device")
        .expect("device");
    device.smart_downloads = true;
    let query = format!(
        r#"{{ smartDownloads(deviceId: "{}") {{ sizeBytes partIndex work {{ title }} }} }}"#,
        fixture.device
    );
    let next = json!([{ "sizeBytes": 1_000, "partIndex": 0, "work": { "title": "Film" } }]);
    for (case, budget, files, expected) in [
        (
            "exact fit",
            1_500,
            Files::Ready,
            json!([
                { "sizeBytes": 750, "partIndex": 0, "work": { "title": "Multipart" } },
                { "sizeBytes": 750, "partIndex": 1, "work": { "title": "Multipart" } },
            ]),
        ),
        ("later part too big", 1_000, Files::Ready, next.clone()),
        ("later part unready", 1_500, Files::Unready(parts[1]), next),
    ] {
        device.download_budget_bytes = Some(budget);
        fixture
            .storage
            .upsert_device(&device)
            .await
            .expect("device");
        let resp = schema(&fixture, files)
            .execute(viewer_request(query.clone(), &fixture.viewer))
            .await;
        assert!(resp.errors.is_empty(), "{case}: {:?}", resp.errors);
        assert_eq!(
            resp.data.into_json().expect("json")["smartDownloads"],
            expected,
            "{case}"
        );
    }
}

async fn fulfill_movie(storage: &dyn Storage, user: UserId, work: WorkId, at: OffsetDateTime) {
    let id = MediaRequestId::new();
    storage
        .upsert_media_request(&MediaRequest {
            id,
            kind: WorkKind::Movie,
            title: "Requested movie".into(),
            year: None,
            external_ids: vec![],
            quality: Default::default(),
            seasons: vec![],
            episodes: vec![],
            monitor_future: false,
            status: RequestStatus::Available,
            origin: RequestOrigin::Noflex,
            requested_by: Some(user),
            requested_by_name: None,
            made_by: None,
            created_at: at - time::Duration::days(30),
            updated_at: at,
            decided_by: None,
            decided_at: None,
            decision_note: None,
            comment: None,
            poster: None,
            aired: Default::default(),
            aired_checked_at: None,
            anime: false,
            language: None,
            library_id: None,
            plugin_id: None,
            connection_id: None,
            options: Default::default(),
            upstream_ref: None,
            upstream_url: None,
            upstream_state: None,
            monitored: false,
            progress: None,
            downloads: vec![],
            message: None,
            attempts: 0,
            next_sync_at: None,
            last_synced_at: None,
            work_id: Some(work),
        })
        .await
        .expect("request");
    for (action, actor, at, from_status, to_status) in [
        (
            "created",
            Some(user),
            at - time::Duration::days(30),
            None,
            RequestStatus::Approved,
        ),
        (
            "available",
            None,
            at,
            Some(RequestStatus::Importing),
            RequestStatus::Available,
        ),
    ] {
        storage
            .append_request_event(&RequestEvent {
                request_id: id,
                at,
                actor,
                action: action.into(),
                from_status,
                to_status: Some(to_status),
                detail: None,
                changes: vec![],
            })
            .await
            .expect("request event");
    }
}

#[tokio::test]
async fn one_fulfilled_movie_helps_predictive_downloads_after_active_viewing() {
    let fixture = fixture().await;
    let storage = fixture.storage.as_ref();
    let user = fixture.viewer.id;
    let library = fixture.library;
    let (active, _) = film(storage, library, "Active", &[500]).await;
    storage
        .record_playback_progress(user, PlayTarget::Work(active), 1_000)
        .await
        .expect("progress");
    film(storage, library, "Other", &[1_000]).await;
    let (requested, parts) = film(storage, library, "Requested", &[750, 750]).await;
    let (older, _) = film(storage, library, "Older request", &[750]).await;
    let (missing, _) = film(storage, library, "No files", &[]).await;
    let hidden_library = Library {
        id: LibraryId::new(),
        name: "Hidden".into(),
        ..Default::default()
    };
    storage
        .upsert_library(&hidden_library)
        .await
        .expect("hidden library");
    let (hidden, _) = film(storage, hidden_library.id, "Hidden request", &[750]).await;
    let now = OffsetDateTime::now_utc();
    for (work, hours_ago) in [(hidden, 1), (missing, 2), (requested, 3), (older, 4)] {
        // Too old for Continue Watching, but already started as far as
        // ordinary recommendations are concerned.
        storage
            .apply_watch_state(
                user,
                PlayTarget::Work(work),
                false,
                Some(1_000),
                now - time::Duration::days(120),
            )
            .await
            .expect("old progress");
        fulfill_movie(storage, user, work, now - time::Duration::hours(hours_ago)).await;
    }

    let query = format!(
        r#"{{ smartDownloads(deviceId: "{}") {{ work {{ title }} }} }}"#,
        fixture.device
    );
    let downloads = async |files| {
        let resp = schema(&fixture, files)
            .execute(viewer_request(query.clone(), &fixture.viewer))
            .await;
        assert!(resp.errors.is_empty(), "{:?}", resp.errors);
        resp.data.into_json().expect("json")["smartDownloads"]
            .as_array()
            .expect("downloads")
            .iter()
            .map(|file| file["work"]["title"].as_str().expect("title").to_owned())
            .collect::<Vec<_>>()
    };
    assert!(downloads(Files::Ready).await.is_empty());
    let mut device = storage
        .get_device(fixture.device)
        .await
        .expect("get device")
        .expect("device");
    device.smart_downloads = true;
    storage.upsert_device(&device).await.expect("device");
    storage
        .set_downloads_allowed(false)
        .await
        .expect("disable downloads");
    assert!(downloads(Files::Ready).await.is_empty());
    storage
        .set_downloads_allowed(true)
        .await
        .expect("enable downloads");

    let ordinary = downloads(Files::Unready(parts[1])).await;
    assert_eq!(ordinary.len(), 3, "{ordinary:?}");
    assert_eq!(ordinary[0], "Active");
    assert_eq!(
        downloads(Files::Ready).await,
        [
            "Active",
            &ordinary[1],
            "Requested",
            "Requested",
            &ordinary[2]
        ]
    );
    device.download_budget_bytes = Some(2_500);
    storage.upsert_device(&device).await.expect("device");
    assert_eq!(
        downloads(Files::Ready).await,
        ordinary,
        "the entire request must fit"
    );

    storage
        .mark_played(user, PlayTarget::Work(requested), true)
        .await
        .expect("played");
    assert_eq!(
        downloads(Files::Ready).await,
        ["Active", &ordinary[1], "Older request"]
    );
}

#[tokio::test]
async fn refuses_someone_elses_device_and_a_title_outside_their_libraries() {
    let fixture = fixture().await;
    let schema = schema(&fixture, Files::Ready);

    let resp = schema
        .execute(request(&fixture, &fixture.stranger, fixture.device))
        .await;
    assert_eq!(resp.errors[0].message, "device not found");

    fixture
        .storage
        .revoke_library_access(fixture.viewer.id, fixture.library)
        .await
        .expect("revoke");
    let resp = schema
        .execute(request(&fixture, &fixture.viewer, fixture.device))
        .await;
    assert_eq!(resp.errors[0].message, "media file not found");
}

#[tokio::test]
async fn only_an_administrator_turns_downloads_off_and_then_none_are_offered() {
    let fixture = fixture().await;
    let schema = schema(&fixture, Files::Ready);
    let as_user = |query: &str, is_admin: bool| {
        Request::new(query)
            .data(Principal {
                user_id: fixture.viewer.id,
                is_admin,
                session_id: None,
            })
            .data(RequestUser {
                user_id: fixture.viewer.id,
                is_admin,
            })
    };
    let turn_off = "mutation { setDownloadsAllowed(allowed: false) }";

    let refused = schema.execute(as_user(turn_off, false)).await;
    assert_eq!(refused.errors[0].message, "administrator required");
    let allowed = schema.execute("{ serverInfo { downloadsAllowed } }").await;
    assert_eq!(
        allowed.data.into_json().expect("json")["serverInfo"]["downloadsAllowed"],
        true
    );

    let done = schema.execute(as_user(turn_off, true)).await;
    assert!(done.errors.is_empty(), "{:?}", done.errors);
    let info = schema.execute("{ serverInfo { downloadsAllowed } }").await;
    assert_eq!(
        info.data.into_json().expect("json")["serverInfo"]["downloadsAllowed"],
        false
    );

    let resp = schema
        .execute(request(&fixture, &fixture.viewer, fixture.device))
        .await;
    assert_eq!(
        resp.errors[0].message,
        "This server doesn’t allow downloads."
    );
    let code = resp.errors[0]
        .extensions
        .as_ref()
        .and_then(|extensions| extensions.get("code"));
    assert_eq!(
        code,
        Some(&async_graphql::Value::from("DOWNLOADS_NOT_ALLOWED"))
    );
}

async fn show(fixture: &Fixture, title: &str) -> (Work, Work) {
    let series = Work {
        kind: WorkKind::Series,
        ..work(fixture.library, title)
    };
    let season = Work {
        kind: WorkKind::Season,
        parent_id: Some(series.id),
        index_number: Some(1),
        ..work(fixture.library, "Season 1")
    };
    for work in [&series, &season] {
        fixture.storage.upsert_work(work).await.expect("show");
    }
    (series, season)
}

async fn episode(
    fixture: &Fixture,
    season: &Work,
    number: i32,
    sizes: &[u64],
) -> (WorkId, Vec<MediaFileId>) {
    let episode = Work {
        kind: WorkKind::Episode,
        parent_id: Some(season.id),
        parent_index: season.index_number,
        index_number: Some(number),
        ..work(fixture.library, &format!("Episode {number}"))
    };
    fixture
        .storage
        .upsert_work(&episode)
        .await
        .expect("episode");
    let parts = add_parts(fixture.storage.as_ref(), &episode, sizes).await;
    (episode.id, parts)
}

async fn execute(fixture: &Fixture, files: Files, query: String) -> Value {
    let resp = schema(fixture, files)
        .execute(viewer_request(query, &fixture.viewer))
        .await;
    assert!(resp.errors.is_empty(), "{:?}", resp.errors);
    resp.data.into_json().expect("json")
}

fn set_subscription(device: DeviceId, series: WorkId, count: i32, paused: Option<bool>) -> String {
    let paused = paused.map_or_else(String::new, |paused| format!(", paused: {paused}"));
    format!(
        r#"mutation {{ setDeviceSeriesSubscription(deviceId: "{device}", seriesId: "{series}", episodeCount: {count}{paused}) {{ seriesId episodeCount paused series {{ id title }} }} }}"#
    )
}

fn plan_query(device: DeviceId, held: &str) -> String {
    format!(
        r#"{{ automaticDownloadPlan(deviceId: "{device}", held: [{held}]) {{
        downloadsAllowed predictiveEnabled wifiOnly budgetBytes asOf
        candidates {{ workId subscriptionSeriesId files {{ partIndex sizeBytes }} }}
        held {{ workId playedAt unsubscribed }}
    }} }}"#
    )
}

async fn plan(fixture: &Fixture, files: Files, device: DeviceId, held: &str) -> Value {
    execute(fixture, files, plan_query(device, held)).await["automaticDownloadPlan"].take()
}

fn held_item(work: WorkId, series: WorkId) -> String {
    format!(r#"{{ workId: "{work}", subscriptionSeriesId: "{series}" }}"#)
}

fn candidate(work: WorkId, series: WorkId, sizes: &[u64]) -> Value {
    json!({
        "workId": work, "subscriptionSeriesId": series,
        "files": sizes.iter().enumerate().map(|(part, size)| json!({ "partIndex": part, "sizeBytes": size })).collect::<Vec<_>>(),
    })
}

#[tokio::test]
async fn subscriptions_are_owned_per_device_and_hide_inaccessible_series() {
    let fixture = fixture().await;
    let (series, season) = show(&fixture, "Series").await;
    let other = register_device(fixture.storage.as_ref(), &fixture.viewer).await;
    let (work, _) = episode(&fixture, &season, 1, &[100]).await;
    let device = fixture.device;
    let series_id = series.id;
    let list = |device| {
        format!(
            r#"{{ deviceSeriesSubscriptions(deviceId: "{device}") {{ seriesId episodeCount paused series {{ id title }} }} }}"#
        )
    };
    let remove = format!(
        r#"mutation {{ removeDeviceSeriesSubscription(deviceId: "{device}", seriesId: "{series_id}") }}"#
    );
    let set = set_subscription(device, series_id, 2, None);
    let for_stranger = schema(&fixture, Files::Ready);
    for query in [
        set.clone(),
        remove.clone(),
        list(device),
        plan_query(device, ""),
    ] {
        let resp = for_stranger
            .execute(viewer_request(query, &fixture.stranger))
            .await;
        assert_eq!(resp.errors[0].message, "device not found");
        assert_eq!(resp.data, async_graphql::Value::Null);
    }
    let too_many = vec![held_item(work, series_id); 513].join(",");
    let resp = for_stranger
        .execute(viewer_request(
            plan_query(device, &too_many),
            &fixture.viewer,
        ))
        .await;
    assert_eq!(resp.errors[0].message, "at most 512 held works are allowed");
    for (id, count, error) in [
        (series_id, 0, "episode count must be 1 to 20"),
        (series_id, 21, "episode count must be 1 to 20"),
        (work, 1, "series not found"),
    ] {
        let resp = for_stranger
            .execute(viewer_request(
                set_subscription(device, id, count, None),
                &fixture.viewer,
            ))
            .await;
        assert_eq!(resp.errors[0].message, error);
    }
    let expected = json!({"seriesId": series_id, "episodeCount": 2, "paused": false, "series": {"id": series_id, "title": "Series"}});
    assert_eq!(
        execute(&fixture, Files::Ready, set.clone()).await["setDeviceSeriesSubscription"],
        expected
    );
    assert_eq!(
        execute(&fixture, Files::Ready, list(device)).await["deviceSeriesSubscriptions"],
        json!([expected])
    );
    assert_eq!(
        execute(&fixture, Files::Ready, list(other)).await["deviceSeriesSubscriptions"],
        json!([])
    );
    assert_eq!(
        plan(&fixture, Files::Ready, other, "").await["candidates"],
        json!([])
    );
    let automatic = plan(&fixture, Files::Ready, device, "").await;
    assert_eq!(
        automatic["candidates"],
        json!([candidate(work, series_id, &[100])])
    );
    assert_eq!(automatic["predictiveEnabled"], false);
    assert_eq!(automatic["wifiOnly"], true);

    fixture
        .storage
        .revoke_library_access(fixture.viewer.id, fixture.library)
        .await
        .expect("revoke");
    assert_eq!(
        execute(&fixture, Files::Ready, list(device)).await["deviceSeriesSubscriptions"],
        json!([])
    );
    assert_eq!(
        execute(&fixture, Files::Ready, remove).await["removeDeviceSeriesSubscription"],
        true
    );
    let refused = for_stranger
        .execute(viewer_request(set, &fixture.viewer))
        .await;
    assert_eq!(refused.errors[0].message, "series not found");
    let denied = plan(&fixture, Files::Ready, device, &held_item(work, series_id)).await;
    assert_eq!(denied["candidates"], json!([]));
    assert_eq!(denied["held"], json!([]));
}

#[tokio::test]
async fn series_candidates_interleave_and_keep_whole_work_offers_without_sharing_the_cap() {
    let fixture = fixture().await;
    let (a, season_a) = show(&fixture, "A").await;
    let (b, season_b) = show(&fixture, "B").await;
    let (a1, a_parts) = episode(&fixture, &season_a, 1, &[700, 800]).await;
    let (a2, _) = episode(&fixture, &season_a, 2, &[500]).await;
    let (b1, _) = episode(&fixture, &season_b, 1, &[800]).await;
    let (b2, _) = episode(&fixture, &season_b, 2, &[500]).await;
    let device = fixture.device;
    for series in [a.id, b.id] {
        execute(
            &fixture,
            Files::Ready,
            set_subscription(device, series, 2, None),
        )
        .await;
    }
    let mut settings = fixture
        .storage
        .get_device(device)
        .await
        .expect("get device")
        .expect("device");
    settings.download_budget_bytes = Some(1_500);
    fixture
        .storage
        .upsert_device(&settings)
        .await
        .expect("save device");
    let response = plan(&fixture, Files::Ready, device, "").await;
    assert_eq!(response["budgetBytes"], 1_500);
    assert_eq!(
        response["candidates"],
        json!([
            candidate(a1, a.id, &[700, 800]),
            candidate(b1, b.id, &[800]),
            candidate(a2, a.id, &[500]),
            candidate(b2, b.id, &[500]),
        ])
    );

    let held = format!(r#"{{ workId: "{a1}" }}"#);
    let unready = plan(&fixture, Files::Unready(a_parts[1]), device, &held).await;
    assert_eq!(
        unready["candidates"][0],
        candidate(a1, a.id, &[]),
        "provenance still promotes the held copy"
    );
    assert_eq!(
        unready["held"],
        json!([{"workId": a1, "playedAt": null, "unsubscribed": false}])
    );
    settings.download_budget_bytes = Some(1_000);
    fixture
        .storage
        .upsert_device(&settings)
        .await
        .expect("save device");
    let oversized = plan(&fixture, Files::Ready, device, "").await;
    assert_eq!(oversized["candidates"][0], candidate(a1, a.id, &[]));
    assert_eq!(oversized["candidates"][1], candidate(b1, b.id, &[800]));
    let none_ready = plan(&fixture, Files::NoneReady, device, "").await;
    assert_eq!(
        none_ready["candidates"],
        json!([
            candidate(a1, a.id, &[]),
            candidate(b1, b.id, &[]),
            candidate(a2, a.id, &[]),
            candidate(b2, b.id, &[]),
        ])
    );

    let (unfinished, _) = film(
        fixture.storage.as_ref(),
        fixture.library,
        "Unfinished",
        &[900],
    )
    .await;
    for work in [a1, unfinished] {
        fixture
            .storage
            .record_playback_progress(fixture.viewer.id, PlayTarget::Work(work), 1_000)
            .await
            .expect("save playback progress");
    }
    settings.smart_downloads = true;
    fixture
        .storage
        .upsert_device(&settings)
        .await
        .expect("enable predictions");
    let predictive = plan(&fixture, Files::Ready, device, "").await;
    let candidates = predictive["candidates"].as_array().expect("candidates");
    assert_eq!(predictive["predictiveEnabled"], true);
    assert_eq!(candidates[0], candidate(a1, a.id, &[]));
    assert_eq!(
        candidates
            .iter()
            .filter(|item| item["workId"] == json!(a1))
            .count(),
        1
    );
    assert_eq!(
        candidates[4],
        json!({"workId": unfinished, "subscriptionSeriesId": null, "files": [{"partIndex": 0, "sizeBytes": 900}]})
    );
}

#[tokio::test]
async fn subscription_candidates_and_cleanup_require_a_regular_same_library_season() {
    let fixture = fixture().await;
    let storage = fixture.storage.as_ref();
    let device = fixture.device;
    let (series, season) = show(&fixture, "Series").await;
    let other = Library {
        id: LibraryId::new(),
        name: "Other".into(),
        ..Default::default()
    };
    storage.upsert_library(&other).await.expect("library");
    storage
        .grant_library_access(fixture.viewer.id, other.id)
        .await
        .expect("library grant");

    let not_a_season = Work {
        id: WorkId::new(),
        kind: WorkKind::Movie,
        ..season.clone()
    };
    let other_library = Work {
        id: WorkId::new(),
        library_id: other.id,
        ..season.clone()
    };
    for parent in [&not_a_season, &other_library] {
        storage
            .upsert_work(parent)
            .await
            .expect("intermediate work");
    }
    let direct_parent = Work {
        index_number: season.index_number,
        ..series.clone()
    };
    let mut held = Vec::new();
    for (parent, number) in [
        (&not_a_season, 1),
        (&other_library, 2),
        (&direct_parent, 3),
        (&season, 4),
    ] {
        let (episode, _) = episode(&fixture, parent, number, &[100]).await;
        held.push(episode);
    }
    let valid = held[3];
    let series = series.id;
    let held = held
        .into_iter()
        .map(|episode| held_item(episode, series))
        .collect::<Vec<_>>()
        .join(",");
    execute(
        &fixture,
        Files::Ready,
        set_subscription(device, series, 1, None),
    )
    .await;
    let active = plan(&fixture, Files::Ready, device, &held).await;
    assert_eq!(
        active["candidates"],
        json!([candidate(valid, series, &[100])])
    );
    assert_eq!(
        active["held"],
        json!([{"workId": valid, "playedAt": null, "unsubscribed": false}])
    );

    let remove = format!(
        r#"mutation {{ removeDeviceSeriesSubscription(deviceId: "{device}", seriesId: "{series}") }}"#
    );
    assert_eq!(
        execute(&fixture, Files::Ready, remove).await["removeDeviceSeriesSubscription"],
        true
    );
    let removed = plan(&fixture, Files::Ready, device, &held).await;
    assert_eq!(
        removed["held"],
        json!([{"workId": valid, "playedAt": null, "unsubscribed": true}])
    );
}

#[tokio::test]
async fn held_cleanup_needs_current_play_or_verified_unsubscribe() {
    let fixture = fixture().await;
    let (series, season) = show(&fixture, "Series").await;
    let (unrelated, _) = show(&fixture, "Unrelated").await;
    let special_season = Work {
        id: WorkId::new(),
        index_number: Some(0),
        ..season.clone()
    };
    fixture
        .storage
        .upsert_work(&special_season)
        .await
        .expect("specials");
    episode(&fixture, &special_season, 1, &[100]).await;
    episode(&fixture, &season, 1, &[]).await;
    let (blocked, _) = episode(&fixture, &season, 2, &[100]).await;
    let (old, _) = episode(&fixture, &season, 3, &[100]).await;
    let (recent, _) = episode(&fixture, &season, 4, &[100]).await;
    let (next, _) = episode(&fixture, &season, 5, &[100]).await;
    let (outside_window, _) = episode(&fixture, &season, 6, &[100]).await;
    let (wrong_parent, _) = episode(&fixture, &season, 7, &[100]).await;
    let unknown = WorkId::new();
    let now = OffsetDateTime::now_utc();
    let storage = fixture.storage.as_ref();
    let device = fixture.device;
    let user = fixture.viewer.id;
    for (work, ago) in [
        (old, Duration::hours(25)),
        (recent, Duration::hours(12)),
        (blocked, Duration::hours(48)),
        (wrong_parent, Duration::hours(48)),
    ] {
        storage
            .apply_watch_state(user, PlayTarget::Work(work), true, None, now - ago)
            .await
            .expect("played");
    }
    let ratings = ["pg", "r"].map(|rating| Tag {
        id: TagId::new(),
        namespace: "parental".into(),
        parent_id: None,
        slug: rating.into(),
        display: rating.into(),
        metadata: Json(Value::Null),
    });
    for rating in &ratings {
        storage.upsert_tag(rating).await.expect("rating tag");
    }
    storage
        .assign_tag(ratings[1].id, TagTarget::Work(blocked), 1.0, "test")
        .await
        .expect("block episode");
    storage
        .set_user_restrictions(&UserRestrictions {
            user_id: user,
            allowed_parental_rating_ids: vec![ratings[0].id],
            allow_unrated: true,
            max_stream_bitrate_bps: None,
            max_concurrent_transcodes: None,
        })
        .await
        .expect("restrictions");
    let series = series.id;
    execute(
        &fixture,
        Files::Ready,
        set_subscription(device, series, 1, None),
    )
    .await;
    let held = [
        (old, series),
        (recent, series),
        (blocked, series),
        (next, series),
        (outside_window, series),
        (unknown, series),
        (wrong_parent, unrelated.id),
    ]
    .map(|(work, provenance)| held_item(work, provenance))
    .join(",");
    let active = plan(&fixture, Files::Ready, device, &held).await;
    assert_eq!(
        active["candidates"],
        json!([candidate(next, series, &[100])])
    );
    let time = |value: &Value| {
        OffsetDateTime::parse(value.as_str().expect("timestamp"), &Rfc3339).expect("RFC3339")
    };
    let as_of = time(&active["asOf"]);
    assert!(as_of - time(&active["held"][0]["playedAt"]) >= Duration::hours(24));
    assert!(as_of - time(&active["held"][1]["playedAt"]) < Duration::hours(24));
    let neutral = |work: WorkId| json!({"workId": work, "playedAt": null, "unsubscribed": false});
    assert_eq!(active["held"].as_array().expect("held").len(), 4);
    assert_eq!(active["held"][2], neutral(next));
    assert_eq!(active["held"][3], neutral(outside_window));
    let duplicate = format!(r#"{held}, {{ workId: "{old}" }}"#);
    let ambiguous = plan(&fixture, Files::Ready, device, &duplicate).await;
    assert_eq!(
        ambiguous["held"],
        json!([&active["held"][1], neutral(next), neutral(outside_window)])
    );

    storage
        .mark_played(user, PlayTarget::Work(blocked), false)
        .await
        .expect("unwatch blocked episode");
    let still_blocked = plan(&fixture, Files::Ready, device, &held).await;
    assert_eq!(
        still_blocked["candidates"], active["candidates"],
        "a blocked unwatched episode cannot take a slot"
    );
    storage
        .mark_played(user, PlayTarget::Work(old), false)
        .await
        .expect("unwatch old episode");
    let rewound = plan(&fixture, Files::Ready, device, &held).await;
    assert_eq!(rewound["held"][0], neutral(old));
    assert_eq!(
        rewound["candidates"],
        json!([candidate(old, series, &[100])])
    );

    execute(
        &fixture,
        Files::Ready,
        set_subscription(device, series, 1, Some(true)),
    )
    .await;
    let paused = plan(&fixture, Files::Ready, device, &held).await;
    assert_eq!(paused["candidates"], json!([]));
    assert_eq!(paused["held"], json!([]));
    execute(
        &fixture,
        Files::Ready,
        set_subscription(device, series, 1, Some(false)),
    )
    .await;
    let resumed = plan(&fixture, Files::Ready, device, &held).await;
    assert_eq!(resumed["candidates"], rewound["candidates"]);
    assert_eq!(resumed["held"], rewound["held"]);

    let remove = format!(
        r#"mutation {{ removeDeviceSeriesSubscription(deviceId: "{device}", seriesId: "{series}") }}"#
    );
    assert_eq!(
        execute(&fixture, Files::Ready, remove).await["removeDeviceSeriesSubscription"],
        true
    );
    let unsubscribed = plan(&fixture, Files::Ready, device, &held).await;
    assert_eq!(unsubscribed["candidates"], json!([]));
    assert_eq!(
        unsubscribed["held"].as_array().expect("checked held").len(),
        4
    );
    assert_eq!(
        unsubscribed["held"][2],
        json!({"workId": next, "playedAt": null, "unsubscribed": true})
    );
    storage
        .set_downloads_allowed(false)
        .await
        .expect("disable downloads");
    let off = plan(&fixture, Files::Ready, device, &held).await;
    assert_eq!(off["downloadsAllowed"], false);
    assert!(time(&off["asOf"]) >= as_of);
    assert_eq!(off["held"], json!([]));

    storage
        .set_downloads_allowed(true)
        .await
        .expect("enable downloads");
    for (id, tag) in [(series, ratings[1].id), (next, ratings[0].id)] {
        storage
            .assign_tag(tag, TagTarget::Work(id), 1.0, "test")
            .await
            .expect("rating");
    }
    assert!(
        storage
            .user_can_access_work(user, next)
            .await
            .expect("episode access")
    );
    let denied_series = plan(&fixture, Files::Ready, device, &held_item(next, series)).await;
    assert_eq!(denied_series["held"], json!([]));
}
