// SPDX-License-Identifier: AGPL-3.0-only

//! Photos' videos through the stream stack: direct play where the client
//! decodes the original, a live transcode read from the loopback lease
//! otherwise, and sessions that follow the photo access rules for as long
//! as they last: owner, album member, partner, a public link's own scope,
//! and the Locked Folder only while it's open. Administrators get nothing.

use std::sync::Arc;

use axum::body::to_bytes;
use noflex_auth::Principal;
use noflex_core::{AlbumId, AudioCodec, ShareLinkId, VideoCodec, VideoProfile, WorkId};
use noflex_graphql::{
    PhotoPlaybackStart, PhotoViewer, PlaybackError, PlaybackRouteKind, PlaybackSession,
    PlaybackSessionService,
    photos::{PhotoCaller, PhotoVaultService as _},
};
use noflex_plugin_host::{BackgroundTaskHandle, BackgroundTaskKind};
use noflex_server::{
    photos::{Deriver, Ingest, PhotoKeys, PhotoStreams, PhotoVault},
    stream::{PlaybackJobAuthorizer as _, ServerPlaybackSessions, master_playlist, serve_job_file},
};
use noflex_storage::{AlbumMember, AlbumRole, PartnerShare, PhotoAlbum, ShareLink};
use noflex_transcoder::{
    ClientCapabilities, FfmpegJobManager, JobStatus, VideoCodecSupport, VideoRange,
};
use time::{Duration, OffsetDateTime};

use super::{
    photo_saver::upload,
    photo_videos::phone_clip,
    photos::{Fixture, fixture, jwt},
};

/// A browser that plays HEVC (Safari, Chrome with a hardware decoder), or
/// one that doesn't.
fn browser(hevc: bool) -> ClientCapabilities {
    let mut caps = ClientCapabilities::web();
    if hevc {
        caps.direct_play[0].video_codecs.push(VideoCodec::H265);
        caps.hls[0].video_codecs.push(VideoCodec::H265);
        caps.video_codecs.push(VideoCodecSupport {
            codec: VideoCodec::H265,
            profiles: vec![VideoProfile::HevcMain, VideoProfile::HevcMain10],
            max_level: None,
            max_bit_depth: Some(10),
            max_width: Some(4096),
            max_height: Some(2304),
            max_pixels: None,
            video_ranges: vec![VideoRange::Sdr, VideoRange::Hlg, VideoRange::Hdr10],
        });
    }
    caps
}

fn start(work: WorkId, capabilities: ClientCapabilities) -> PhotoPlaybackStart {
    PhotoPlaybackStart {
        work,
        motion: false,
        capabilities,
        start_position_ms: None,
        adaptive: false,
    }
}

/// A user's playback from their own login, as the fixture signs them in.
fn viewer(user: noflex_core::UserId) -> PhotoViewer {
    PhotoViewer::User {
        user,
        login: Some(noflex_core::SessionId::from_uuid(user.into_uuid())),
    }
}

fn principal(user: &noflex_storage::domain::User) -> Principal {
    Principal {
        user_id: user.id,
        is_admin: user.is_admin,
        session_id: Some(noflex_core::SessionId::from_uuid(user.id.into_uuid())),
    }
}

struct Streams {
    ingest: Arc<Ingest>,
    transcoder: Arc<FfmpegJobManager>,
    sessions: ServerPlaybackSessions,
    cache: std::path::PathBuf,
}

async fn streams(f: &Fixture, ffmpeg: std::path::PathBuf) -> Streams {
    let keys = Arc::new(
        PhotoKeys::open(f.dir.path(), f.store.clone())
            .await
            .expect("keys"),
    );
    let ingest = Arc::new(Ingest::new(
        f.store.clone(),
        keys,
        f.dir.path().join("photos"),
    ));
    let cache = f.dir.path().join("transcode");
    let transcoder = Arc::new(FfmpegJobManager::new(ffmpeg, cache.clone()));
    let mut cfg = noflex_server::config::TranscoderConfig {
        hwaccel: noflex_server::config::HwAccel::None,
        fallback: noflex_server::config::TranscodeFallback::Auto,
        optimize: Default::default(),
        tonemap_curve: Default::default(),
        ladder: Vec::new(),
    };
    cfg.ladder.push(noflex_server::config::LadderEntry {
        max_pixels: 409_920,
        video_codec: VideoCodec::H264,
        video_profile: VideoProfile::H264High,
        audio_codec: AudioCodec::Aac,
        container: "mpegts".to_string(),
        bitrate_kbps: 2_000,
    });
    let sessions = ServerPlaybackSessions::new(
        f.store.clone(),
        transcoder.clone(),
        Arc::new(cfg),
        noflex_transcoder::HwBackend::Software,
        None,
        jwt(),
    )
    .with_photos(Arc::new(PhotoStreams::new(ingest.clone())));
    Streams {
        ingest,
        transcoder,
        sessions,
        cache,
    }
}

/// A shell script standing in for ffmpeg, running until it's stopped.
fn sleeping_ffmpeg(dir: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let mock = dir.join("ffmpeg-sleeps");
    std::fs::write(&mock, "#!/bin/sh\nsleep 30\n").expect("mock");
    std::fs::set_permissions(&mock, std::fs::Permissions::from_mode(0o755)).expect("mode");
    mock
}

/// The owner's phone clip, landed with its pictures made and its probe
/// kept; `None` without an ffmpeg that writes one. Each name is a clip of
/// its own.
async fn landed_clip(f: &Fixture, s: &Streams, name: &str) -> Option<WorkId> {
    let title = format!("title={name}");
    let clip = phone_clip(f.dir.path(), &["-metadata", &title], name)?;
    let (_, work) = upload(f, name, &clip).await;
    assert_eq!(
        Deriver::new(s.ingest.clone(), "ffmpeg".into())
            .run_once()
            .await,
        1
    );
    Some(work)
}

/// Whether `job` stopped (or is gone), given a moment: a linear job's
/// ffmpeg is killed by the task watching it.
async fn stopped(s: &Streams, job: &str) -> bool {
    for _ in 0..100 {
        let status = s.transcoder.registry().get(job).await.map(|job| job.status);
        if status != Some(JobStatus::Running) {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

fn job_of(session: &PlaybackSession) -> String {
    session.job_id.clone().expect("a transcode").to_string()
}

async fn body(response: axum::response::Response) -> (axum::http::StatusCode, Vec<u8>) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body")
        .to_vec();
    (status, bytes)
}

/// A browser without HEVC gets an iPhone's HLG HEVC transcoded live from
/// the file lent on the loopback listener, without where it was taken; one
/// that plays HEVC gets the original from the photos' own range route.
#[tokio::test]
async fn hevc_plays_directly_where_it_can_and_transcodes_live_where_it_cant() {
    let f = fixture().await;
    let s = streams(&f, "ffmpeg".into()).await;
    let Some(work) = landed_clip(&f, &s, "IMG_0001.MOV").await else {
        return;
    };

    let direct = s
        .sessions
        .start_photo(viewer(f.owner.id), start(work, browser(true)))
        .await
        .expect("direct play");
    assert_eq!(direct.route, PlaybackRouteKind::Direct);
    let (path, token) = direct.url.split_once("?token=").expect("signed");
    assert!(
        path.starts_with(&format!("/photos/assets/{work}/files/")),
        "{path}"
    );
    assert_eq!(
        noflex_auth::verify_media_token(&jwt(), token).map(|c| c.target),
        Some(format!("photo:{work}"))
    );
    assert!(direct.progress_token.is_none(), "a photo keeps no progress");

    let live = s
        .sessions
        .start_photo(viewer(f.owner.id), start(work, browser(false)))
        .await
        .expect("transcode");
    assert_eq!(live.route, PlaybackRouteKind::Transcode);
    assert_eq!(
        (live.decision.target.width, live.decision.target.height),
        (Some(180), Some(320)),
        "sized as shown, upright"
    );
    let job = job_of(&live);
    let master = master_playlist(s.transcoder.registry(), &job, None).await;
    let (_, master) = body(master).await;
    let master = String::from_utf8(master).expect("text");
    let variant = master
        .lines()
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .expect("a variant")
        .to_string();
    let (status, playlist) =
        body(serve_job_file(&s.transcoder, &s.cache, &job, &variant, None).await).await;
    assert!(status.is_success(), "{status}");
    let playlist = String::from_utf8(playlist).expect("text");
    let segment = playlist
        .lines()
        .find(|line| line.ends_with(".m4s"))
        .expect("a segment")
        .to_string();
    let init = playlist
        .split("URI=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("an init segment")
        .to_string();
    let (status, segment) =
        body(serve_job_file(&s.transcoder, &s.cache, &job, &segment, None).await).await;
    assert!(status.is_success(), "{status}");
    assert!(segment.len() > 1000, "a segment encoded: {}", segment.len());
    let (_, init) = body(serve_job_file(&s.transcoder, &s.cache, &job, &init, None).await).await;
    for bytes in [&init, &segment] {
        assert!(
            !bytes.windows(8).any(|w| w == b"+48.8584"),
            "where it was taken stays behind"
        );
    }
    PlaybackSessionService::stop(&s.sessions, f.owner.id, &job)
        .await
        .expect("stop");
}

/// Who may start a photo's stream, and who may keep fetching it: the owner,
/// an album member while they are one, a partner; never another user or an
/// administrator.
#[tokio::test]
async fn photo_streams_follow_who_may_see_the_photo() {
    let f = fixture().await;
    let s = streams(&f, sleeping_ffmpeg(f.dir.path())).await;
    let Some(work) = landed_clip(&f, &s, "IMG_0002.MOV").await else {
        return;
    };
    let chrome = || start(work, browser(false));

    for stranger in [&f.other, &f.admin] {
        assert!(matches!(
            s.sessions.start_photo(viewer(stranger.id), chrome()).await,
            Err(PlaybackError::MediaNotFound)
        ));
    }
    let owners = s
        .sessions
        .start_photo(viewer(f.owner.id), chrome())
        .await
        .expect("the owner plays it");
    let job = job_of(&owners);
    s.sessions
        .authorize_job(&principal(&f.owner), &job)
        .await
        .expect("the owner fetches it");
    assert!(
        s.sessions
            .authorize_job(&principal(&f.admin), &job)
            .await
            .is_err(),
        "an administrator has no way in"
    );
    assert!(
        s.sessions
            .authorize_job(&principal(&f.other), &job)
            .await
            .is_err()
    );

    // An album member, while they are one.
    let now = OffsetDateTime::now_utc();
    let album = PhotoAlbum {
        id: AlbumId::new(),
        owner_id: f.owner.id,
        title: "Shared".into(),
        description: None,
        cover_work_id: None,
        fidelity: None,
        created_at: now,
        updated_at: now,
        item_count: 0,
        member_count: 0,
    };
    f.store.create_photo_album(&album).await.expect("album");
    f.store
        .add_photo_album_items(album.id, f.owner.id, &[work], now)
        .await
        .expect("add");
    f.store
        .set_photo_album_member(&AlbumMember {
            album_id: album.id,
            user_id: f.other.id,
            role: AlbumRole::Viewer,
            added_at: now,
        })
        .await
        .expect("member");
    let members = s
        .sessions
        .start_photo(viewer(f.other.id), chrome())
        .await
        .expect("a member plays it");
    let job = job_of(&members);
    s.sessions
        .authorize_job(&principal(&f.other), &job)
        .await
        .expect("a member fetches it");
    f.store
        .remove_photo_album_member(album.id, f.other.id, OffsetDateTime::now_utc())
        .await
        .expect("leave");
    assert!(
        s.sessions
            .authorize_job(&principal(&f.other), &job)
            .await
            .is_err(),
        "nothing more once they've left"
    );
    assert!(stopped(&s, &job).await);
    assert!(matches!(
        s.sessions.start_photo(viewer(f.other.id), chrome()).await,
        Err(PlaybackError::MediaNotFound)
    ));

    // A partner the owner shares their library with.
    f.store
        .set_partner_share(&PartnerShare {
            owner_id: f.owner.id,
            partner_id: f.other.id,
            since: None,
            in_timeline: false,
            created_at: OffsetDateTime::now_utc(),
            people: Vec::new(),
        })
        .await
        .expect("partner");
    s.sessions
        .start_photo(viewer(f.other.id), chrome())
        .await
        .expect("a partner plays it");
    for session in [owners] {
        let _ = PlaybackSessionService::stop(&s.sessions, f.owner.id, &job_of(&session)).await;
    }
}

/// A public link plays only what it shows, always as a stream the server
/// writes, and stops the moment the link goes.
#[tokio::test]
async fn a_public_link_streams_only_what_it_shows_while_it_lives() {
    let f = fixture().await;
    let s = streams(&f, sleeping_ffmpeg(f.dir.path())).await;
    let (Some(shown), Some(hidden)) = (
        landed_clip(&f, &s, "IMG_0003.MOV").await,
        landed_clip(&f, &s, "IMG_0004.MOV").await,
    ) else {
        return;
    };
    let now = OffsetDateTime::now_utc();
    let link = ShareLink {
        id: ShareLinkId::new(),
        owner_id: f.owner.id,
        album_id: None,
        title: None,
        created_at: now,
        expires_at: Some(now + Duration::days(1)),
        password_hash: None,
        allow_download: false,
        item_count: 0,
    };
    f.store
        .create_share_link(&link, &[shown])
        .await
        .expect("link");
    let by_link = PhotoViewer::Link(link.id);
    assert!(matches!(
        s.sessions
            .start_photo(by_link, start(hidden, browser(true)))
            .await,
        Err(PlaybackError::MediaNotFound)
    ));
    let session = s
        .sessions
        .start_photo(by_link, start(shown, browser(true)))
        .await
        .expect("the link plays it");
    assert_eq!(
        session.route,
        PlaybackRouteKind::Transcode,
        "never the file's own bytes, even to a client that plays them"
    );
    let job = job_of(&session);
    // Its URLs are signed for the link's owner's stream, which the link
    // alone keeps open.
    let token = session.url.split_once("?token=").expect("signed").1;
    let claims = noflex_auth::verify_media_token(&jwt(), token).expect("token");
    assert_eq!(claims.target, format!("job:{job}"));
    assert_eq!(claims.session, None);
    let anyone = Principal {
        user_id: claims.user,
        is_admin: false,
        session_id: None,
    };
    s.sessions
        .authorize_job(&anyone, &job)
        .await
        .expect("the link's viewer fetches it");

    f.store.delete_share_link(link.id).await.expect("delete");
    assert!(
        s.sessions.authorize_job(&anyone, &job).await.is_err(),
        "a deleted link stops its streams"
    );
    assert!(stopped(&s, &job).await);
}

/// A locked video plays only from the session holding its folder open,
/// and its stream ends when the folder locks.
#[tokio::test]
async fn a_locked_video_plays_only_while_its_folder_is_open() {
    let f = fixture().await;
    let s = streams(&f, sleeping_ffmpeg(f.dir.path())).await;
    let Some(work) = landed_clip(&f, &s, "IMG_0005.MOV").await else {
        return;
    };
    let vault = PhotoVault::new(
        f.store.clone(),
        jwt(),
        s.ingest.clone(),
        BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoImports),
    );
    let caller = PhotoCaller {
        user: f.owner.id,
        session: Some(noflex_core::SessionId::from_uuid(f.owner.id.into_uuid())),
        library: f.library,
    };
    vault
        .set_up_locked_folder(caller, "correct horse battery")
        .await
        .expect("set up");
    vault
        .move_photos(caller, &[work], true)
        .await
        .expect("locked");
    let chrome = || start(work, browser(false));

    // Another of the owner's sessions doesn't hold it open.
    let elsewhere = PhotoViewer::User {
        user: f.owner.id,
        login: Some(noflex_core::SessionId::new()),
    };
    assert!(matches!(
        s.sessions.start_photo(elsewhere, chrome()).await,
        Err(PlaybackError::Locked)
    ));
    let session = s
        .sessions
        .start_photo(viewer(f.owner.id), chrome())
        .await
        .expect("plays while open");
    let job = job_of(&session);
    s.sessions
        .authorize_job(&principal(&f.owner), &job)
        .await
        .expect("fetched while open");

    vault.lock_locked_folder(caller);
    assert!(
        stopped(&s, &job).await,
        "its transcode stops when it locks, asked for nothing"
    );
    assert!(
        s.sessions
            .authorize_job(&principal(&f.owner), &job)
            .await
            .is_err(),
        "nothing more once it locks"
    );
    assert!(matches!(
        s.sessions.start_photo(viewer(f.owner.id), chrome()).await,
        Err(PlaybackError::Locked)
    ));
    // Nobody else ever, open or not.
    assert!(matches!(
        s.sessions.start_photo(viewer(f.admin.id), chrome()).await,
        Err(PlaybackError::MediaNotFound)
    ));
}
