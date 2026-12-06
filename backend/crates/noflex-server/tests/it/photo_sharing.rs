// SPDX-License-Identifier: AGPL-3.0-only

//! Shared photos over HTTP: album members' signed URLs, public links' own
//! narrow route, and the trash sweep taking purged files off the disk.

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{HeaderValue, Request, StatusCode, header},
};
use noflex_core::{AlbumId, SessionId, ShareLinkId, UserId, WorkId};
use noflex_plugin_host::{BackgroundTaskHandle, BackgroundTaskKind};
use noflex_server::photos::{Deriver, Ingest, PhotoKeys, PhotoVault, TrashSweeper};
use noflex_storage::{AlbumMember, AlbumRole, PhotoAlbum, PhotoChange, ShareLink};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt;

use crate::photos::{Fixture, bearer, fixture, jwt};

/// A PNG of one colour, so each seed is a different photo.
fn png(seed: u8) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(64, 48, image::Rgb([seed, 255 - seed, 90]));
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

async fn get(
    f: &Fixture,
    uri: &str,
    who: Option<&noflex_storage::domain::User>,
) -> axum::response::Response {
    let mut request = Request::builder().method("GET").uri(uri);
    if let Some(who) = who {
        request = request.header(header::AUTHORIZATION, bearer(who));
    }
    f.app
        .clone()
        .oneshot(request.body(Body::empty()).expect("request"))
        .await
        .expect("response")
}

/// `uri` asked again for a copy kept as `etag`: `304` only while `who`
/// may still see it.
async fn revalidate(
    f: &Fixture,
    uri: &str,
    who: Option<&noflex_storage::domain::User>,
    etag: &HeaderValue,
) -> StatusCode {
    let mut request = Request::builder()
        .method("GET")
        .uri(uri)
        .header(header::IF_NONE_MATCH, etag);
    if let Some(who) = who {
        request = request.header(header::AUTHORIZATION, bearer(who));
    }
    f.app
        .clone()
        .oneshot(request.body(Body::empty()).expect("request"))
        .await
        .expect("response")
        .status()
}

/// A copy a viewer may keep only by asking again, and what it's named by.
fn kept_until_asked(response: &axum::response::Response) -> HeaderValue {
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-cache"
    );
    response.headers()[header::ETAG].clone()
}

/// Upload `seed`'s photo as the owner and make its pictures.
async fn landed(f: &Fixture, seed: u8) -> WorkId {
    let bytes = png(seed);
    let upload = crate::photos::begin(f, &bytes, None).await;
    let response = f
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/photos/uploads/{}", upload.id))
                .header(header::AUTHORIZATION, bearer(&f.owner))
                .body(Body::from(bytes))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::CREATED);
    let body: serde_json::Value = serde_json::from_slice(
        &to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body"),
    )
    .expect("json");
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
    Deriver::new(ingest, "/bin/false".into()).run_once().await;
    WorkId::from_uuid(uuid::Uuid::parse_str(body["workId"].as_str().expect("id")).expect("uuid"))
}

fn link_token(link: ShareLinkId) -> String {
    noflex_auth::issue_bucketed_media_token(
        &jwt(),
        UserId::from_uuid(uuid::Uuid::nil()),
        None,
        &noflex_graphql::shared_photo_token_target(link),
        OffsetDateTime::now_utc(),
    )
    .expect("token")
}

fn album(owner: UserId) -> PhotoAlbum {
    let now = OffsetDateTime::now_utc();
    PhotoAlbum {
        id: AlbumId::new(),
        owner_id: owner,
        title: "Shared".into(),
        description: None,
        cover_work_id: None,
        fidelity: None,
        created_at: now,
        updated_at: now,
        item_count: 0,
        member_count: 0,
    }
}

#[tokio::test]
async fn album_members_open_its_photos_by_signed_url_and_lose_them_on_leaving() {
    let f = fixture().await;
    let work = landed(&f, 10).await;
    let album = album(f.owner.id);
    f.store.create_photo_album(&album).await.expect("album");
    f.store
        .add_photo_album_items(album.id, f.owner.id, &[work], OffsetDateTime::now_utc())
        .await
        .expect("add");
    let thumb = format!("/photos/assets/{work}/thumb");
    assert_eq!(
        get(&f, &thumb, Some(&f.other)).await.status(),
        StatusCode::NOT_FOUND
    );
    f.store
        .set_photo_album_member(&AlbumMember {
            album_id: album.id,
            user_id: f.other.id,
            role: AlbumRole::Viewer,
            added_at: OffsetDateTime::now_utc(),
        })
        .await
        .expect("member");
    assert_eq!(
        get(&f, &thumb, Some(&f.other)).await.status(),
        StatusCode::OK
    );
    // As a client loads it: by a URL signed for the member, with no header.
    let token = noflex_auth::issue_bucketed_media_token(
        &jwt(),
        f.other.id,
        Some(SessionId::from_uuid(f.other.id.into_uuid())),
        &format!("photo:{work}"),
        OffsetDateTime::now_utc(),
    )
    .expect("token");
    let signed = format!("{thumb}?token={token}");
    let served = get(&f, &signed, None).await;
    assert_eq!(served.status(), StatusCode::OK);
    let etag = kept_until_asked(&served);
    assert_eq!(
        revalidate(&f, &signed, None, &etag).await,
        StatusCode::NOT_MODIFIED
    );
    assert_eq!(
        get(&f, &thumb, Some(&f.admin)).await.status(),
        StatusCode::NOT_FOUND,
        "an administrator who isn't a member gets nothing"
    );
    f.store
        .remove_photo_album_member(album.id, f.other.id, OffsetDateTime::now_utc())
        .await
        .expect("remove");
    assert_eq!(get(&f, &signed, None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        revalidate(&f, &signed, None, &etag).await,
        StatusCode::NOT_FOUND,
        "a kept copy isn't confirmed once its share is taken back"
    );
}

#[tokio::test]
async fn a_public_link_serves_only_its_pictures_without_their_place() {
    let f = fixture().await;
    let shown = landed(&f, 20).await;
    let hidden = landed(&f, 30).await;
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
    let token = link_token(link.id);
    let url = |work: WorkId, file: &str| {
        format!("/photos/shared/{}/{work}/{file}?token={token}", link.id)
    };

    let served = get(&f, &url(shown, "thumb"), None).await;
    assert_eq!(served.status(), StatusCode::OK);
    assert_eq!(served.headers()[header::CONTENT_TYPE], "image/jpeg");
    let etag = kept_until_asked(&served);
    assert_eq!(
        revalidate(&f, &url(shown, "thumb"), None, &etag).await,
        StatusCode::NOT_MODIFIED
    );
    assert_eq!(served.headers()["x-robots-tag"], "noindex");
    let jpeg = to_bytes(served.into_body(), usize::MAX)
        .await
        .expect("body");
    image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).expect("a jpeg");
    assert!(
        !jpeg.windows(4).any(|w| w == b"Exif"),
        "a shared picture carries no EXIF, so no place"
    );
    assert_eq!(
        get(&f, &url(shown, "preview"), None).await.status(),
        StatusCode::OK
    );

    for (uri, why) in [
        (url(shown, "original"), "never the original"),
        (url(shown, "download"), "downloads aren't allowed"),
        (url(hidden, "thumb"), "a photo the link doesn't show"),
        (
            format!("/photos/shared/{}/{shown}/thumb", link.id),
            "no token",
        ),
        (
            format!(
                "/photos/shared/{}/{shown}/thumb?token={}",
                link.id,
                link_token(ShareLinkId::new())
            ),
            "another link's token",
        ),
        (
            format!("/photos/shared/{}/{shown}/thumb?token=nonsense", link.id),
            "a forged token",
        ),
    ] {
        assert_eq!(
            get(&f, &uri, None).await.status(),
            StatusCode::NOT_FOUND,
            "{why}"
        );
    }
    // A signed-in user's own token is no way in either.
    let theirs = noflex_auth::issue_bucketed_media_token(
        &jwt(),
        f.owner.id,
        None,
        &format!("photo:{shown}"),
        now,
    )
    .expect("token");
    assert_eq!(
        get(
            &f,
            &format!("/photos/shared/{}/{shown}/thumb?token={theirs}", link.id),
            None
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    let mut allowed = link.clone();
    allowed.allow_download = true;
    f.store.update_share_link(&allowed).await.expect("allow");
    let download = get(&f, &url(shown, "download"), None).await;
    assert_eq!(download.status(), StatusCode::OK);
    assert!(
        download.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .expect("ascii")
            .starts_with("attachment; filename=\"photo-")
    );

    f.store
        .change_photo_assets(f.owner.id, &[shown], &PhotoChange::Trash(now))
        .await
        .expect("trash");
    assert_eq!(
        get(&f, &url(shown, "thumb"), None).await.status(),
        StatusCode::NOT_FOUND,
        "a trashed photo leaves its links"
    );
    f.store
        .change_photo_assets(f.owner.id, &[shown], &PhotoChange::Restore)
        .await
        .expect("restore");
    assert_eq!(
        get(&f, &url(shown, "thumb"), None).await.status(),
        StatusCode::OK
    );

    let mut expired = allowed.clone();
    expired.expires_at = Some(now - Duration::minutes(1));
    f.store.update_share_link(&expired).await.expect("expire");
    assert_eq!(
        get(&f, &url(shown, "thumb"), None).await.status(),
        StatusCode::NOT_FOUND,
        "an expired link serves nothing, whatever its URLs say"
    );
    f.store.update_share_link(&allowed).await.expect("renew");
    f.store.delete_share_link(link.id).await.expect("delete");
    assert_eq!(
        get(&f, &url(shown, "thumb"), None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        revalidate(&f, &url(shown, "thumb"), None, &etag).await,
        StatusCode::NOT_FOUND,
        "a kept copy isn't confirmed once its link is gone"
    );
}

/// A two-second clip as a phone writes one, with where it was taken.
fn located_clip(dir: &std::path::Path) -> Option<Vec<u8>> {
    let out = dir.join("located.mov");
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y"])
        .args(["-f", "lavfi", "-i", "testsrc=size=160x120:rate=15:d=2"])
        .args(["-f", "lavfi", "-i", "sine=d=2"])
        .args(["-pix_fmt", "yuv420p", "-c:v", "mpeg4", "-c:a", "aac"])
        .args(["-metadata", "location=+37.7749-122.4194/"])
        .args(["-metadata:s:v", "location=+37.7749-122.4194/"])
        .arg(&out)
        .status()
        .is_ok_and(|status| status.success());
    if !made {
        eprintln!("skipped: no ffmpeg to make a clip with");
        return None;
    }
    Some(std::fs::read(&out).expect("clip"))
}

#[tokio::test]
async fn a_public_link_plays_a_video_without_where_it_was_taken() {
    let f = fixture().await;
    let Some(clip) = located_clip(f.dir.path()) else {
        return;
    };
    assert!(
        clip.windows(8).any(|w| w == b"+37.7749"),
        "the clip says where"
    );
    let upload = noflex_storage::PhotoUpload {
        id: noflex_core::MediaFileId::new(),
        library_id: f.library,
        file_name: "located.mov".into(),
        size_bytes: clip.len() as u64,
        checksum: hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&clip)),
        device_asset_id: None,
        fidelity: None,
        taken_at_hint: None,
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    let upload = match f
        .store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin")
    {
        noflex_storage::UploadStart::New(upload) => upload,
        other => panic!("expected a new upload, got {other:?}"),
    };
    let sent = crate::photos::send(
        &f,
        &f.owner,
        "PUT",
        &format!("/photos/uploads/{}", upload.id),
        None,
        clip,
    )
    .await;
    assert_eq!(sent.status(), StatusCode::CREATED);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(sent.into_body(), usize::MAX).await.expect("body"))
            .expect("json");
    let video = WorkId::from_uuid(
        uuid::Uuid::parse_str(body["workId"].as_str().expect("id")).expect("uuid"),
    );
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
    Deriver::new(ingest, "ffmpeg".into()).run_once().await;
    let still = landed(&f, 60).await;

    let now = OffsetDateTime::now_utc();
    let mut link = ShareLink {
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
        .create_share_link(&link, &[video, still])
        .await
        .expect("link");
    let token = link_token(link.id);
    let url = |work: WorkId, file: &str| {
        format!("/photos/shared/{}/{work}/{file}?token={token}", link.id)
    };

    assert_eq!(
        get(&f, &url(video, "thumb"), None).await.status(),
        StatusCode::OK,
        "a video's poster shows"
    );
    let played = get(&f, &url(video, "video"), None).await;
    assert_eq!(played.status(), StatusCode::OK);
    assert_eq!(played.headers()[header::CONTENT_TYPE], "video/mp4");
    assert_eq!(played.headers()[header::CACHE_CONTROL], "no-store");
    let mp4 = to_bytes(played.into_body(), usize::MAX)
        .await
        .expect("body");
    assert!(mp4.windows(4).any(|w| w == b"moov"), "an MP4");
    assert!(
        !mp4.windows(8).any(|w| w == b"+37.7749"),
        "nothing of where it was taken"
    );
    let probe = f.dir.path().join("played.mp4");
    std::fs::write(&probe, &mp4).expect("write");
    let probed = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format_tags:stream_tags"])
        .args(["-show_entries", "stream=codec_type", "-of", "json"])
        .arg(&probe)
        .output()
        .expect("ffprobe");
    let probed = String::from_utf8_lossy(&probed.stdout);
    assert!(
        probed.contains("\"video\"") && probed.contains("\"audio\""),
        "{probed}"
    );
    assert!(!probed.contains("location"), "{probed}");

    for (uri, why) in [
        (url(still, "video"), "a photo has no video"),
        (url(video, "download"), "downloads aren't allowed"),
        (url(video, "original"), "never the original"),
        (
            format!("/photos/shared/{}/{video}/video", link.id),
            "no token",
        ),
    ] {
        assert_eq!(
            get(&f, &uri, None).await.status(),
            StatusCode::NOT_FOUND,
            "{why}"
        );
    }
    link.allow_download = true;
    f.store.update_share_link(&link).await.expect("allow");
    let saved = get(&f, &url(video, "download"), None).await;
    assert_eq!(saved.status(), StatusCode::OK);
    let disposition = saved.headers()[header::CONTENT_DISPOSITION]
        .to_str()
        .expect("ascii")
        .to_string();
    assert!(
        disposition.starts_with("attachment; filename=\"video-") && disposition.ends_with(".mp4\""),
        "{disposition}"
    );
    let saved = to_bytes(saved.into_body(), usize::MAX).await.expect("body");
    assert!(!saved.windows(8).any(|w| w == b"+37.7749"));

    link.expires_at = Some(now - Duration::minutes(1));
    f.store.update_share_link(&link).await.expect("expire");
    assert_eq!(
        get(&f, &url(video, "video"), None).await.status(),
        StatusCode::NOT_FOUND,
        "an expired link plays nothing"
    );
}

#[tokio::test]
async fn the_trash_sweep_deletes_expired_photos_and_their_files() {
    let f = fixture().await;
    let kept = landed(&f, 40).await;
    let expired = landed(&f, 50).await;
    let media = f
        .store
        .photo_original_file(expired)
        .await
        .expect("media")
        .expect("original");
    let thumb = f
        .store
        .photo_derivative(
            expired,
            noflex_storage::PhotoDerivativeKind::Thumb,
            noflex_storage::PhotoImageFormat::Jpeg,
        )
        .await
        .expect("thumb")
        .expect("made");
    assert!(std::path::Path::new(&media.path).exists());
    assert!(std::path::Path::new(&thumb.path).exists());
    let now = OffsetDateTime::now_utc();
    f.store
        .change_photo_assets(
            f.owner.id,
            &[expired],
            &PhotoChange::Trash(now - Duration::days(31)),
        )
        .await
        .expect("trash long ago");
    f.store
        .change_photo_assets(
            f.owner.id,
            &[kept],
            &PhotoChange::Trash(now - Duration::days(29)),
        )
        .await
        .expect("trash lately");
    let before = f.store.photo_usage(f.library).await.expect("usage");

    let tasks = noflex_plugin_host::BackgroundTasks::default();
    let sweeper = TrashSweeper::new(f.store.clone())
        .with_task(tasks.register(noflex_plugin_host::BackgroundTaskKind::PhotoTrash));
    assert_eq!(sweeper.sweep(now).await, 1);
    let reported = tasks.snapshot()[0].last_run.clone().expect("reported");
    assert_eq!((reported.done, reported.failed), (1, 0));
    assert!(
        f.store
            .get_photo_asset(expired)
            .await
            .expect("gone")
            .is_none()
    );
    assert!(f.store.get_photo_asset(kept).await.expect("kept").is_some());
    assert!(
        f.store
            .photo_usage(f.library)
            .await
            .expect("usage")
            .stored_bytes
            < before.stored_bytes
    );
    // The purge queues its files; the vault takes queued files off the disk.
    let queued = f.store.photo_file_removals(100).await.expect("queued");
    assert!(queued.contains(&media.path) && queued.contains(&thumb.path));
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
    PhotoVault::new(
        f.store.clone(),
        jwt(),
        ingest,
        BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoImports),
    )
    .remove_orphaned_files()
    .await;
    assert!(!std::path::Path::new(&media.path).exists());
    assert!(!std::path::Path::new(&thumb.path).exists());
    assert!(
        f.store
            .photo_file_removals(100)
            .await
            .expect("left")
            .is_empty()
    );
}
