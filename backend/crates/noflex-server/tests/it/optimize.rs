// SPDX-License-Identifier: AGPL-3.0-only
//
// The smart-transcoding pipeline against real ffmpeg: from a viewer's device
// and watch history to a playable optimized version.

use std::{path::Path, sync::Arc};

use axum::{body::to_bytes, response::Response};
use noflex_core::{
    AudioCodec, DeviceId, EditionId, LibraryId, MediaFileId, MediaRequestId, MetadataStatus,
    PlayTarget, SessionId, UserId, VideoCodec, VideoProfile, WorkId, WorkKind,
};
use noflex_graphql::{ActiveStreamRecord, PlaybackSession, PlaybackSessionService, PlaybackStart};
use noflex_server::{
    config::OptimizeConfig, file_serve::RootCapability, optimize_worker::OptimizeWorker,
    optimized_serve,
};
use noflex_storage::{
    Storage,
    domain::{
        Device, DeviceSeriesSubscription, Edition, Library, MediaFile, OptimizedVersion,
        OptimizedVersionStatus, SmartTranscodeMark, SmartTranscodeOutcome,
        SmartTranscodingSettings, User, Work,
    },
    requests::{MediaRequest, RequestEvent, RequestOrigin, RequestStatus},
};
use noflex_storage_turso::TursoStore;
use noflex_transcoder::{
    AudioCodecSupport, ClientCapabilities, HlsProfile, HlsSegmentContainer, HwBackend,
    VideoCodecSupport,
    optimize::{OptimizeTarget, version_plays},
    probe::ProbeReport,
};
use time::OffsetDateTime;

struct Idle;

#[async_trait::async_trait]
impl PlaybackSessionService for Idle {
    async fn start(
        &self,
        _user: UserId,
        _login: Option<SessionId>,
        _request: PlaybackStart,
    ) -> Result<PlaybackSession, noflex_graphql::PlaybackError> {
        Err(noflex_graphql::PlaybackError::Internal(anyhow::anyhow!(
            "not used"
        )))
    }
    async fn stop(
        &self,
        _user: UserId,
        _session_id: &str,
    ) -> Result<(), noflex_graphql::PlaybackError> {
        Ok(())
    }
    async fn active_streams(
        &self,
    ) -> Result<Vec<ActiveStreamRecord>, noflex_graphql::PlaybackError> {
        Ok(Vec::new())
    }
}

/// A client that decodes H.264 and AAC over fragmented-MP4 HLS, and direct-plays
/// nothing, so any source needs a version.
fn h264_client() -> ClientCapabilities {
    ClientCapabilities {
        direct_play: vec![],
        hls: vec![HlsProfile {
            segment_container: HlsSegmentContainer::Fmp4,
            video_codecs: vec![VideoCodec::H264],
            audio_codecs: vec![AudioCodec::Aac],
        }],
        video_codecs: vec![VideoCodecSupport {
            codec: VideoCodec::H264,
            profiles: vec![VideoProfile::H264High, VideoProfile::H264Main],
            max_level: None,
            max_bit_depth: Some(8),
            max_width: None,
            max_height: Some(1080),
            max_pixels: None,
            video_ranges: vec![],
        }],
        audio_codecs: vec![AudioCodecSupport {
            codec: AudioCodec::Aac,
            max_channels: Some(6),
        }],
        subtitle_codecs: vec![],
        max_height: Some(1080),
        max_bitrate_bps: None,
    }
}

/// A 10-second source no browser plays directly, with two audio tracks.
fn make_source(path: &Path) -> bool {
    std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(["-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=10"])
        .args(["-f", "lavfi", "-i", "sine=f=440:d=10"])
        .args(["-f", "lavfi", "-i", "sine=f=880:d=10"])
        .args(["-map", "0", "-map", "1", "-map", "2"])
        .args([
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
        ])
        .args(["-b:v", "200k", "-c:a", "libmp3lame"])
        .args([
            "-metadata:s:a:0",
            "language=eng",
            "-metadata:s:a:1",
            "language=jpn",
        ])
        .arg(path)
        .status()
        .is_ok_and(|status| status.success())
}

struct Fixture {
    store: Arc<TursoStore>,
    user: UserId,
    media: MediaFile,
    dir: std::path::PathBuf,
}

async fn fixture(source: &Path, dir: std::path::PathBuf) -> Fixture {
    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let now = OffsetDateTime::now_utc();
    let user = User {
        id: UserId::new(),
        username: "viewer".to_string(),
        display_name: None,
        password_hash: "argon2id$placeholder".to_string(),
        is_admin: true,
        role: noflex_core::UserRole::Admin,
        created_at: now,
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    store.upsert_user(&user).await.expect("user");
    let library = Library {
        id: LibraryId::new(),
        name: "Films".to_string(),
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let work = Work {
        id: WorkId::new(),
        kind: WorkKind::Movie,
        parent_id: None,
        library_id: library.id,
        title: "Source".to_string(),
        sort_title: "source".to_string(),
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
    };
    store.upsert_work(&work).await.expect("work");
    let edition = Edition {
        chapters_source: Default::default(),
        id: EditionId::new(),
        work_id: work.id,
        name: "Default".to_string(),
        runtime_ms: Some(10_000),
        chapters: vec![],
    };
    store.upsert_edition(&edition).await.expect("edition");
    let probe = noflex_scanner::ffprobe::probe_media_file(source, None)
        .await
        .expect("probe");
    let media = MediaFile {
        id: MediaFileId::new(),
        edition_id: edition.id,
        path: source.display().to_string(),
        part_index: 0,
        size_bytes: std::fs::metadata(source).expect("source").len(),
        mtime: now,
        container: Some("matroska".to_string()),
        probe: async_graphql::Json(serde_json::to_value(&probe).expect("probe json")),
        subtitle_tracks: vec![],
    };
    store.upsert_media_file(&media).await.expect("media");
    store
        .record_playback_progress(user.id, PlayTarget::Work(work.id), 1_000)
        .await
        .expect("progress");
    store
        .upsert_device(&Device {
            id: DeviceId::new(),
            user_id: user.id,
            name: "Phone".to_string(),
            client: None,
            capabilities: async_graphql::Json(
                serde_json::to_value(h264_client()).expect("capabilities"),
            ),
            smart_transcode: true,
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
    Fixture {
        store,
        user: user.id,
        media,
        dir,
    }
}

fn worker(fixture: &Fixture, config: OptimizeConfig) -> OptimizeWorker {
    OptimizeWorker {
        storage: fixture.store.clone(),
        playback: Arc::new(Idle),
        plugins: None,
        config,
        ladder: vec![],
        ffmpeg_path: "ffmpeg".into(),
        backend: HwBackend::Software,
        vaapi_device: None,
        gpu_tonemap: false,
        vaapi_tonemap: None,
        decoder: Default::default(),
        tonemap_curve: Default::default(),
        dir: fixture.dir.join("optimized"),
        wake: Default::default(),
        pressure: Default::default(),
        turns: Default::default(),
    }
}

fn config() -> OptimizeConfig {
    OptimizeConfig {
        encode_video: vec![VideoCodec::H264],
        ..Default::default()
    }
}

async fn text(response: Response) -> String {
    assert!(response.status().is_success(), "{}", response.status());
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[tokio::test]
async fn a_watched_title_becomes_a_playable_version_with_every_audio_track() {
    let dir = std::env::temp_dir().join(format!("noflex-optimize-it-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.clone()).await;
    let worker = worker(&fixture, config());

    worker.plan().await.expect("plan");
    worker
        .plan()
        .await
        .expect("planning twice queues nothing new");
    let queued = fixture.store.list_optimized_versions().await.expect("list");
    assert_eq!(queued.len(), 1, "{queued:?}");
    assert_eq!(queued[0].status, OptimizedVersionStatus::Queued);

    assert!(worker.run_next().await.expect("run"));
    assert!(!worker.run_next().await.expect("nothing left"));

    let version = fixture
        .store
        .get_optimized_version(queued[0].id)
        .await
        .expect("get")
        .expect("version");
    assert_eq!(
        version.status,
        OptimizedVersionStatus::Ready,
        "{:?}",
        version.error
    );
    let path = version.path.clone().expect("path");
    assert_eq!(
        std::fs::metadata(&path).expect("file").len(),
        version.size_bytes.expect("size")
    );
    assert!(
        !Path::new(&format!("{}.raw.mp4", path.trim_end_matches(".mp4"))).exists(),
        "intermediate output is cleaned up"
    );

    let probe: ProbeReport =
        serde_json::from_value(version.probe.clone().expect("probe")).expect("probe");
    assert_eq!(probe.audio.len(), 2, "every audio track survives");
    assert!(version_plays(&probe, &h264_client()));

    // The manifests lead to each track, and each of those resolves.
    let store: Arc<dyn Storage> = fixture.store.clone();
    let master =
        text(optimized_serve::serve_master(&store, version.clone(), Some("tok")).await).await;
    assert!(master.contains("LANGUAGE=\"eng\""), "{master}");
    assert!(master.contains("LANGUAGE=\"jpn\""), "{master}");
    assert!(master.contains("video.m3u8?token=tok"), "{master}");
    let root = RootCapability::new(&worker.dir).await.expect("root");
    let video =
        text(optimized_serve::serve_part(&version, &root, "video.m3u8", Some("tok"), None).await)
            .await;
    assert!(video.contains("#EXT-X-BYTERANGE"), "{video}");
    assert!(video.contains("file?token=tok"), "{video}");
    let audio_track = master
        .split("URI=\"")
        .nth(1)
        .and_then(|rest| rest.split('?').next())
        .expect("audio playlist");
    let audio =
        text(optimized_serve::serve_part(&version, &root, audio_track, None, None).await).await;
    let init_name = audio
        .split("URI=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("init segment");
    let init = optimized_serve::serve_part(&version, &root, init_name, None, None).await;
    assert!(init.status().is_success());
    let ranged =
        optimized_serve::serve_part(&version, &root, "file", None, Some("bytes=0-99")).await;
    assert_eq!(ranged.status(), axum::http::StatusCode::PARTIAL_CONTENT);
    let unknown = optimized_serve::serve_part(&version, &root, "audio_99.m3u8", None, None).await;
    assert_eq!(unknown.status(), axum::http::StatusCode::NOT_FOUND);

    // Using it stamps it, which is what eviction looks at.
    let used = fixture
        .store
        .get_optimized_version(version.id)
        .await
        .expect("get")
        .expect("version");
    assert!(used.last_used_at.is_some());

    // A changed source makes the version stale; a re-plan replaces it.
    let mut changed = fixture.media.clone();
    changed.size_bytes += 1;
    fixture
        .store
        .upsert_media_file(&changed)
        .await
        .expect("media");
    worker.plan().await.expect("plan");
    let after = fixture.store.list_optimized_versions().await.expect("list");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].status, OptimizedVersionStatus::Queued);
    assert_eq!(after[0].source_size, changed.size_bytes);
    assert!(!Path::new(&path).exists(), "the stale file is gone");

    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn an_administrators_folder_and_limits_replace_the_configured_ones() {
    let dir = std::env::temp_dir().join(format!("noflex-optimize-it-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.clone()).await;
    let worker = worker(&fixture, config());
    let chosen = dir.join("chosen");
    std::fs::create_dir_all(&chosen).unwrap();
    // Folders an administrator picks may hold things of theirs.
    let theirs = chosen.join("holiday.mp4");
    std::fs::write(&theirs, b"not ours").unwrap();
    let unknown_version = chosen.join(format!("{}.mp4", uuid::Uuid::now_v7()));
    std::fs::write(&unknown_version, b"left by a crash").unwrap();

    let set = |max_storage_gb, max_version_gb| SmartTranscodingSettings {
        dir: Some(chosen.display().to_string()),
        max_storage_gb,
        max_version_gb,
    };
    fixture
        .store
        .set_smart_transcoding_settings(&set(Some(0), None))
        .await
        .unwrap();
    worker.plan().await.expect("plan");
    assert!(
        !worker.run_next().await.expect("run"),
        "the setting's quota wins over the configured 200 GB"
    );
    assert!(theirs.exists(), "a file that isn't ours survives the sweep");
    assert!(!unknown_version.exists(), "our own orphan doesn't");

    fixture
        .store
        .set_smart_transcoding_settings(&set(None, Some(1)))
        .await
        .unwrap();
    worker.plan().await.expect("plan");
    assert!(worker.run_next().await.expect("run"));
    let versions = fixture.store.list_optimized_versions().await.unwrap();
    let path = versions[0].path.as_deref().expect("finished");
    assert!(
        Path::new(path).starts_with(&chosen),
        "written to the chosen folder, not {path}"
    );

    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn nothing_runs_without_quota_or_an_opted_in_device() {
    let dir = std::env::temp_dir().join(format!("noflex-optimize-it-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.clone()).await;

    let no_room = worker(
        &fixture,
        OptimizeConfig {
            max_storage_gb: 0,
            ..config()
        },
    );
    no_room.plan().await.expect("plan");
    assert!(
        !no_room.run_next().await.expect("run"),
        "a full quota starts no job"
    );

    // Opting out empties the queue on the next plan.
    let mut devices = fixture
        .store
        .devices_for_user(fixture.user)
        .await
        .expect("devices");
    let mut device = devices.pop().expect("device");
    device.smart_transcode = false;
    fixture.store.upsert_device(&device).await.expect("device");
    no_room.plan().await.expect("plan");
    assert!(
        fixture
            .store
            .list_optimized_versions()
            .await
            .expect("list")
            .is_empty()
    );

    std::fs::remove_dir_all(dir).ok();
}

/// The fixture's device, which is the only one.
async fn phone(fixture: &Fixture) -> Device {
    fixture
        .store
        .devices_for_user(fixture.user)
        .await
        .expect("devices")
        .pop()
        .expect("device")
}

async fn turn_smart_transcoding_off(fixture: &Fixture) {
    let mut device = phone(fixture).await;
    device.smart_transcode = false;
    fixture.store.upsert_device(&device).await.expect("device");
}

async fn work_of(fixture: &Fixture, media: &MediaFile) -> WorkId {
    fixture
        .store
        .work_for_media_file(media.id)
        .await
        .expect("work")
        .expect("work")
        .id
}

async fn mark(fixture: &Fixture, work: WorkId, device: Option<DeviceId>) {
    fixture
        .store
        .add_smart_transcode_mark(&SmartTranscodeMark {
            user_id: fixture.user,
            work_id: work,
            device_id: device,
            created_at: OffsetDateTime::now_utc(),
            outcome: None,
            media_file_ids: vec![],
        })
        .await
        .expect("mark");
}

async fn only_mark(fixture: &Fixture) -> SmartTranscodeMark {
    let mut marks = fixture
        .store
        .smart_transcode_marks_for_user(fixture.user)
        .await
        .expect("marks");
    assert_eq!(marks.len(), 1, "{marks:?}");
    marks.pop().expect("mark")
}

/// A second film from the same file, for a test that needs two titles.
async fn another_title(fixture: &Fixture) -> MediaFile {
    let now = OffsetDateTime::now_utc();
    let original = fixture
        .store
        .work_for_media_file(fixture.media.id)
        .await
        .expect("work")
        .expect("work");
    let work = Work {
        id: WorkId::new(),
        title: "Another".to_string(),
        sort_title: "another".to_string(),
        ..original
    };
    fixture.store.upsert_work(&work).await.expect("work");
    let edition = Edition {
        chapters_source: Default::default(),
        id: EditionId::new(),
        work_id: work.id,
        name: "Default".to_string(),
        runtime_ms: Some(10_000),
        chapters: vec![],
    };
    fixture
        .store
        .upsert_edition(&edition)
        .await
        .expect("edition");
    let path = format!("{}.copy.mkv", fixture.media.path);
    std::fs::copy(&fixture.media.path, &path).expect("copy");
    let media = MediaFile {
        id: MediaFileId::new(),
        edition_id: edition.id,
        path,
        mtime: now,
        ..fixture.media.clone()
    };
    fixture
        .store
        .upsert_media_file(&media)
        .await
        .expect("media");
    media
}

#[tokio::test]
async fn a_fulfilled_request_prepares_only_for_predictive_download_devices() {
    let dir = tempfile::Builder::new()
        .prefix("noflex-request-assist-")
        .tempdir()
        .unwrap();
    let source = dir.path().join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.path().into()).await;
    let storage = fixture.store.as_ref();
    let requested = another_title(&fixture).await;
    let requested_work = work_of(&fixture, &requested).await;
    let id = MediaRequestId::new();
    let now = OffsetDateTime::now_utc();
    storage
        .upsert_media_request(&MediaRequest {
            id,
            kind: WorkKind::Movie,
            title: "Another".into(),
            year: None,
            external_ids: vec![],
            quality: Default::default(),
            seasons: vec![],
            episodes: vec![],
            monitor_future: false,
            status: RequestStatus::Available,
            origin: RequestOrigin::Noflex,
            requested_by: Some(fixture.user),
            requested_by_name: None,
            made_by: None,
            created_at: now,
            updated_at: now,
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
            work_id: Some(requested_work),
        })
        .await
        .expect("request");
    for (action, actor, from_status, to_status) in [
        ("created", Some(fixture.user), None, RequestStatus::Approved),
        (
            "available",
            None,
            Some(RequestStatus::Importing),
            RequestStatus::Available,
        ),
    ] {
        storage
            .append_request_event(&RequestEvent {
                request_id: id,
                at: now,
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
    let mut transcode_only = phone(&fixture).await;
    let mut download_only = Device {
        id: DeviceId::new(),
        smart_downloads: true,
        smart_transcode: false,
        ..transcode_only.clone()
    };
    storage
        .upsert_device(&download_only)
        .await
        .expect("download device");
    let worker = worker(
        &fixture,
        OptimizeConfig {
            recommendations: 0,
            encode_video: vec![VideoCodec::H264, VideoCodec::H265],
            ..config()
        },
    );
    worker.plan().await.expect("plan");
    let versions = storage.list_optimized_versions().await.expect("versions");
    assert_eq!(versions.len(), 2, "{versions:?}");
    assert_eq!(versions[0].media_file_id, fixture.media.id);
    assert_eq!(versions[0].priority, 0);
    assert_eq!(versions[1].media_file_id, requested.id);
    assert_eq!(versions[1].priority, i32::MAX);
    let target = |version: &OptimizedVersion| {
        serde_json::from_value::<OptimizeTarget>(version.plan.clone()).expect("target")
    };
    assert!(target(&versions[0]).devices.contains(&transcode_only.id));
    assert_eq!(target(&versions[1]).devices, [download_only.id]);

    storage
        .set_downloads_allowed(false)
        .await
        .expect("disable downloads");
    worker.plan().await.expect("plan");
    let versions = storage.list_optimized_versions().await.expect("versions");
    assert_eq!(versions.len(), 1, "{versions:?}");
    assert_eq!(versions[0].media_file_id, fixture.media.id);

    storage
        .set_downloads_allowed(true)
        .await
        .expect("allow downloads");
    download_only.smart_downloads = false;
    storage
        .upsert_device(&download_only)
        .await
        .expect("opt out");
    worker.plan().await.expect("plan");
    let versions = storage.list_optimized_versions().await.expect("versions");
    assert_eq!(versions.len(), 1, "{versions:?}");
    assert_eq!(versions[0].media_file_id, fixture.media.id);
    assert_eq!(versions[0].priority, 0);

    let mut hevc = h264_client();
    hevc.hls[0].video_codecs = vec![VideoCodec::H265];
    hevc.video_codecs[0].codec = VideoCodec::H265;
    hevc.video_codecs[0].profiles = vec![VideoProfile::HevcMain];
    transcode_only.capabilities = async_graphql::Json(serde_json::to_value(hevc).unwrap());
    storage
        .upsert_device(&transcode_only)
        .await
        .expect("transcode device");
    mark(&fixture, requested_work, Some(transcode_only.id)).await;
    worker.plan().await.expect("mark plan");
    let marked = storage
        .optimized_versions_for_media(requested.id)
        .await
        .expect("marked version");
    assert_eq!(marked.len(), 1, "{marked:?}");
    assert!(marked[0].priority < 0);

    download_only.smart_downloads = true;
    storage
        .upsert_device(&download_only)
        .await
        .expect("opt back in");
    worker.plan().await.expect("mark and assist plan");
    let versions = storage
        .optimized_versions_for_media(requested.id)
        .await
        .expect("marked and assisted versions");
    assert_eq!(versions.len(), 2, "{versions:?}");
    let original = versions
        .iter()
        .find(|version| version.id == marked[0].id)
        .unwrap();
    assert_eq!(original.priority, marked[0].priority);
    assert_eq!(original.plan, marked[0].plan);
    let assist = versions
        .iter()
        .find(|version| version.id != original.id)
        .unwrap();
    assert_eq!(assist.priority, i32::MAX);
    assert_eq!(target(assist).devices, [download_only.id]);
}

async fn series_with_episode(fixture: &Fixture) -> (WorkId, WorkId, MediaFileId) {
    let store = fixture.store.as_ref();
    let media = another_title(fixture).await;
    let mut episode = store.work_for_media_file(media.id).await.unwrap().unwrap();
    let series = Work {
        id: WorkId::new(),
        kind: WorkKind::Series,
        title: "Show".into(),
        sort_title: "show".into(),
        ..episode.clone()
    };
    let season = Work {
        id: WorkId::new(),
        kind: WorkKind::Season,
        parent_id: Some(series.id),
        title: "Season 1".into(),
        sort_title: "season 1".into(),
        index_number: Some(1),
        ..series.clone()
    };
    episode.kind = WorkKind::Episode;
    episode.parent_id = Some(season.id);
    episode.parent_index = Some(1);
    episode.index_number = Some(1);
    for work in [&series, &season, &episode] {
        store.upsert_work(work).await.expect("work");
    }
    (series.id, episode.id, media.id)
}

#[tokio::test]
async fn a_subscription_prepares_without_predictions_and_stops_when_paused_or_removed() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.path().into()).await;
    let (series, _, episode_media) = series_with_episode(&fixture).await;
    let store = fixture.store.as_ref();
    let mut device = phone(&fixture).await;
    device.smart_transcode = false;
    device.download_budget_bytes = Some(1);
    store.upsert_device(&device).await.unwrap();
    let mut subscription = DeviceSeriesSubscription {
        device_id: device.id,
        series_id: series,
        episode_count: 1,
        paused: false,
    };
    store
        .set_device_series_subscription(fixture.user, &subscription)
        .await
        .unwrap();

    let versions = worker(&fixture, config());
    assert!(versions.plan().await.unwrap().is_empty(), "device budget");
    device.download_budget_bytes = None;
    store.upsert_device(&device).await.unwrap();
    let capped = worker(
        &fixture,
        OptimizeConfig {
            max_version_gb: Some(0),
            ..config()
        },
    );
    assert!(capped.plan().await.unwrap().is_empty(), "server cap");
    store.set_downloads_allowed(false).await.unwrap();
    assert!(versions.plan().await.unwrap().is_empty(), "download policy");
    store.set_downloads_allowed(true).await.unwrap();

    versions.plan().await.unwrap();
    let queued = store.list_optimized_versions().await.unwrap();
    assert_eq!(queued.len(), 1, "no guesses: {queued:?}");
    assert_eq!(queued[0].media_file_id, episode_media);
    assert!(queued[0].priority < 0);
    let target = serde_json::from_value::<OptimizeTarget>(queued[0].plan.clone()).unwrap();
    assert_eq!(target.devices, [device.id]);

    for paused in [true, false] {
        subscription.paused = paused;
        store
            .set_device_series_subscription(fixture.user, &subscription)
            .await
            .unwrap();
        versions.plan().await.unwrap();
        assert_eq!(
            store.list_optimized_versions().await.unwrap().is_empty(),
            paused
        );
    }
    assert!(
        store
            .remove_device_series_subscription(fixture.user, device.id, series)
            .await
            .unwrap()
    );
    versions.plan().await.unwrap();
    assert!(store.list_optimized_versions().await.unwrap().is_empty());
}

#[tokio::test]
async fn subscriptions_only_prioritize_playable_variants_for_their_own_devices() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.path().into()).await;
    let (series, episode, episode_media) = series_with_episode(&fixture).await;
    let store = fixture.store.as_ref();
    let mut ordinary = phone(&fixture).await;
    let subscriber = Device {
        id: DeviceId::new(),
        smart_transcode: false,
        ..ordinary.clone()
    };
    let mut ts = h264_client();
    ts.hls[0].segment_container = HlsSegmentContainer::Ts;
    let incompatible = Device {
        id: DeviceId::new(),
        capabilities: async_graphql::Json(serde_json::to_value(ts).unwrap()),
        ..subscriber.clone()
    };
    for device in [&subscriber, &incompatible] {
        store.upsert_device(device).await.unwrap();
        store
            .set_device_series_subscription(
                fixture.user,
                &DeviceSeriesSubscription {
                    device_id: device.id,
                    series_id: series,
                    episode_count: 1,
                    paused: false,
                },
            )
            .await
            .unwrap();
    }
    let mut hevc = h264_client();
    hevc.hls[0].video_codecs = vec![VideoCodec::H265];
    hevc.video_codecs[0].codec = VideoCodec::H265;
    hevc.video_codecs[0].profiles = vec![VideoProfile::HevcMain];
    ordinary.capabilities = async_graphql::Json(serde_json::to_value(hevc).unwrap());
    store.upsert_device(&ordinary).await.unwrap();
    store
        .record_playback_progress(fixture.user, PlayTarget::Work(episode), 1_000)
        .await
        .unwrap();

    let worker = worker(
        &fixture,
        OptimizeConfig {
            recommendations: 0,
            encode_video: vec![VideoCodec::H264, VideoCodec::H265],
            ..config()
        },
    );
    let targets = |row: &OptimizedVersion| {
        serde_json::from_value::<OptimizeTarget>(row.plan.clone())
            .unwrap()
            .devices
    };
    worker.plan().await.unwrap();
    let rows = store
        .optimized_versions_for_media(episode_media)
        .await
        .unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    let subscribed = rows
        .iter()
        .find(|row| targets(row) == [subscriber.id])
        .unwrap();
    assert!(subscribed.priority < 0);
    let predicted = rows
        .iter()
        .find(|row| targets(row) == [ordinary.id])
        .unwrap();
    assert!(predicted.priority >= 0);
    let movie = store
        .optimized_versions_for_media(fixture.media.id)
        .await
        .unwrap();
    assert_eq!(movie.len(), 1);
    assert_eq!(targets(&movie[0]), [ordinary.id]);

    mark(&fixture, episode, Some(ordinary.id)).await;
    worker.plan().await.unwrap();
    let marked = store
        .get_optimized_version(predicted.id)
        .await
        .unwrap()
        .unwrap();
    assert!(marked.priority < subscribed.priority);
    assert_eq!(targets(&marked), [ordinary.id]);
    let still_subscribed = store
        .get_optimized_version(subscribed.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still_subscribed.priority, subscribed.priority);
    assert_eq!(targets(&still_subscribed), [subscriber.id]);

    ordinary.capabilities = subscriber.capabilities.clone();
    store.upsert_device(&ordinary).await.unwrap();
    worker.plan().await.unwrap();
    let shared = store
        .optimized_versions_for_media(episode_media)
        .await
        .unwrap();
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0].id, subscribed.id, "reuse the exact variant");
    assert_eq!(shared[0].priority, marked.priority);
    assert_eq!(targets(&shared[0]), [ordinary.id, subscriber.id]);
}

#[tokio::test]
async fn a_mark_is_for_the_devices_it_names_until_its_taken_back() {
    let dir = std::env::temp_dir().join(format!("noflex-mark-scope-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.clone()).await;
    turn_smart_transcoding_off(&fixture).await;
    let worker = worker(&fixture, config());
    let work = work_of(&fixture, &fixture.media).await;
    let device = phone(&fixture).await.id;

    // For all devices with it on, of which there are none: nothing to do, and saying so.
    mark(&fixture, work, None).await;
    worker.plan().await.expect("plan");
    assert_eq!(
        only_mark(&fixture).await.outcome,
        Some(SmartTranscodeOutcome::NoDevices)
    );
    assert!(
        fixture
            .store
            .list_optimized_versions()
            .await
            .unwrap()
            .is_empty()
    );

    // For this device, whatever its setting: queued, and ahead of any guess.
    fixture
        .store
        .remove_smart_transcode_mark(fixture.user, work, None)
        .await
        .unwrap();
    mark(&fixture, work, Some(device)).await;
    worker.plan().await.expect("plan");
    let planned = only_mark(&fixture).await;
    assert_eq!(planned.outcome, Some(SmartTranscodeOutcome::Planned));
    assert_eq!(planned.media_file_ids, [fixture.media.id]);
    let queued = fixture.store.list_optimized_versions().await.unwrap();
    assert_eq!(queued.len(), 1, "{queued:?}");
    assert!(
        queued[0].priority < 0,
        "ahead of guesses, which count from 0"
    );

    // Unmarked, it leaves the queue.
    fixture
        .store
        .remove_smart_transcode_mark(fixture.user, work, Some(device))
        .await
        .unwrap();
    worker.plan().await.expect("plan");
    assert!(
        fixture
            .store
            .list_optimized_versions()
            .await
            .unwrap()
            .is_empty()
    );

    // A device that's been forgotten takes its mark with it.
    mark(&fixture, work, Some(device)).await;
    fixture
        .store
        .delete_device(fixture.user, device)
        .await
        .unwrap();
    worker.plan().await.expect("plan");
    assert!(
        fixture
            .store
            .smart_transcode_marks_for_user(fixture.user)
            .await
            .unwrap()
            .is_empty()
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn watching_a_marked_title_ends_the_mark_but_having_seen_it_doesnt() {
    let dir = std::env::temp_dir().join(format!("noflex-mark-watch-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.clone()).await;
    let worker = worker(&fixture, config());
    let work = work_of(&fixture, &fixture.media).await;

    // Seen before it was marked: they mean to see it again.
    fixture
        .store
        .mark_played(fixture.user, PlayTarget::Work(work), true)
        .await
        .expect("played");
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    mark(&fixture, work, None).await;
    worker.plan().await.expect("plan");
    assert_eq!(
        only_mark(&fixture).await.outcome,
        Some(SmartTranscodeOutcome::Planned)
    );

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    fixture
        .store
        .mark_played(fixture.user, PlayTarget::Work(work), true)
        .await
        .expect("played");
    worker.plan().await.expect("plan");
    assert!(
        fixture
            .store
            .smart_transcode_marks_for_user(fixture.user)
            .await
            .unwrap()
            .is_empty(),
        "watched since it was marked"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_mark_waiting_for_space_evicts_guesses_and_is_never_evicted_itself() {
    let dir = std::env::temp_dir().join(format!("noflex-mark-space-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.clone()).await;
    let worker = worker(&fixture, config());
    const TWO_GB: u64 = 2 * 1024 * 1024 * 1024;

    // A guess, prepared, and taking up the whole of the server's space. This
    // leaves it at the quota, not over, so nothing evicts it for its own sake.
    worker.plan().await.expect("plan");
    assert!(worker.run_next().await.expect("run"));
    let mut guess = fixture
        .store
        .list_optimized_versions()
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        guess.status,
        OptimizedVersionStatus::Ready,
        "{:?}",
        guess.error
    );
    guess.size_bytes = Some(TWO_GB);
    fixture
        .store
        .update_optimized_version(&guess)
        .await
        .unwrap();
    fixture
        .store
        .set_smart_transcoding_settings(&SmartTranscodingSettings {
            max_storage_gb: Some(2),
            ..Default::default()
        })
        .await
        .unwrap();
    worker.plan().await.expect("plan");
    assert!(
        fixture
            .store
            .get_optimized_version(guess.id)
            .await
            .unwrap()
            .is_some(),
        "a guess at the quota stays until something needs the room"
    );

    let other = another_title(&fixture).await;
    let other_work = work_of(&fixture, &other).await;
    mark(&fixture, other_work, None).await;
    worker.plan().await.expect("plan");
    assert!(
        fixture
            .store
            .get_optimized_version(guess.id)
            .await
            .unwrap()
            .is_none(),
        "the guess made room for what was marked"
    );

    assert!(worker.run_next().await.expect("run"), "and it runs");
    let mut marked = fixture
        .store
        .optimized_versions_for_media(other.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        marked.status,
        OptimizedVersionStatus::Ready,
        "{:?}",
        marked.error
    );
    marked.size_bytes = Some(TWO_GB * 2);
    fixture
        .store
        .update_optimized_version(&marked)
        .await
        .unwrap();
    worker.plan().await.expect("plan");
    assert!(
        fixture
            .store
            .get_optimized_version(marked.id)
            .await
            .unwrap()
            .is_some(),
        "over the quota, but marked"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_subscription_waiting_for_space_displaces_a_cold_prediction() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.path().into()).await;
    let store = fixture.store.as_ref();
    let worker = worker(
        &fixture,
        OptimizeConfig {
            max_storage_gb: 1,
            recommendations: 0,
            ..config()
        },
    );
    worker.plan().await.unwrap();
    assert!(worker.run_next().await.unwrap());
    let mut guess = store
        .optimized_versions_for_media(fixture.media.id)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(guess.status, OptimizedVersionStatus::Ready);
    guess.size_bytes = Some(1024 * 1024 * 1024);
    store.update_optimized_version(&guess).await.unwrap();
    worker.plan().await.unwrap();
    assert!(
        store
            .get_optimized_version(guess.id)
            .await
            .unwrap()
            .is_some()
    );

    let (series, _, episode_media) = series_with_episode(&fixture).await;
    let device = phone(&fixture).await;
    store
        .set_device_series_subscription(
            fixture.user,
            &DeviceSeriesSubscription {
                device_id: device.id,
                series_id: series,
                episode_count: 1,
                paused: false,
            },
        )
        .await
        .unwrap();

    let now = OffsetDateTime::now_utc();
    guess.last_used_at = Some(now);
    store.update_optimized_version(&guess).await.unwrap();
    worker.plan().await.unwrap();
    assert!(
        store
            .get_optimized_version(guess.id)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        !worker.run_next().await.unwrap(),
        "recent playback keeps the copy"
    );

    guess.last_used_at = Some(now - time::Duration::days(2));
    store.update_optimized_version(&guess).await.unwrap();
    worker.plan().await.unwrap();
    assert!(
        store
            .get_optimized_version(guess.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(worker.run_next().await.unwrap());
    let versions = store
        .optimized_versions_for_media(episode_media)
        .await
        .unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].status, OptimizedVersionStatus::Ready);
}

#[tokio::test]
async fn a_copy_left_unwanted_and_unplayed_is_swept_up_while_there_is_room() {
    let dir = std::env::temp_dir().join(format!("noflex-sweep-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mkv");
    if !make_source(&source) {
        eprintln!("ffmpeg unavailable; skipping");
        return;
    }
    let fixture = fixture(&source, dir.clone()).await;
    let worker = worker(&fixture, config());
    let two_days_ago = OffsetDateTime::now_utc() - time::Duration::days(2);

    worker.plan().await.expect("plan");
    assert!(worker.run_next().await.expect("run"));
    let ready = fixture
        .store
        .list_optimized_versions()
        .await
        .unwrap()
        .remove(0);
    assert_eq!(
        ready.status,
        OptimizedVersionStatus::Ready,
        "{:?}",
        ready.error
    );
    let file = std::path::PathBuf::from(ready.path.clone().expect("path"));
    assert!(file.exists());
    let stored = async || fixture.store.get_optimized_version(ready.id).await.unwrap();

    // Still wanted, so it doesn't matter what an earlier plan thought.
    fixture
        .store
        .mark_optimized_version_unwanted(ready.id, two_days_ago)
        .await
        .unwrap();
    worker.plan().await.expect("plan");
    assert_eq!(stored().await.unwrap().unwanted_since, None);

    turn_smart_transcoding_off(&fixture).await;
    worker.plan().await.expect("plan");
    assert!(
        stored().await.expect("kept").unwanted_since.is_some(),
        "out of a plan once is no reason to remake it later"
    );

    let mut played = stored().await.unwrap();
    played.last_used_at = Some(OffsetDateTime::now_utc());
    fixture
        .store
        .update_optimized_version(&played)
        .await
        .unwrap();
    let mut device = phone(&fixture).await;
    device.smart_transcode = true;
    fixture.store.upsert_device(&device).await.unwrap();
    worker.plan().await.expect("plan");
    fixture
        .store
        .mark_optimized_version_unwanted(ready.id, two_days_ago)
        .await
        .unwrap();
    turn_smart_transcoding_off(&fixture).await;
    worker.plan().await.expect("plan");
    assert!(stored().await.is_some(), "someone's just played it");

    played.last_used_at = Some(two_days_ago);
    fixture
        .store
        .update_optimized_version(&played)
        .await
        .unwrap();
    worker.plan().await.expect("plan");
    assert!(stored().await.is_none());
    assert!(!file.exists(), "and it frees the disk");
}
