// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use noflex_core::WorkId;
use noflex_server::photos::{Deriver, EditRenderer, Ingest, Optimizer, PhotoKeys};
use noflex_storage::{
    PhotoCrop, PhotoDerivativeKind, PhotoEditRecipe, PhotoEditState, PhotoFileOrigin,
    PhotoImageFormat, rendition_file,
};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

use super::photos::{Fixture, begin, fixture, noise_png, send};

async fn ingest(f: &Fixture) -> Arc<Ingest> {
    let keys = Arc::new(
        PhotoKeys::open(f.dir.path(), f.store.clone())
            .await
            .expect("keys"),
    );
    Arc::new(Ingest::new(
        f.store.clone(),
        keys,
        f.dir.path().join("photos"),
    ))
}

/// Whether the ffmpeg on hand writes AVIF, which optimized copies need.
fn writes_avif() -> bool {
    let ok = cfg!(target_os = "linux")
        && std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-h", "encoder=libsvtav1"])
            .output()
            .is_ok_and(|o| {
                o.status.success() && String::from_utf8_lossy(&o.stdout).contains("SVT")
            });
    if !ok {
        eprintln!("skipped: no ffmpeg that writes AVIF with SVT-AV1");
    }
    ok
}

async fn land(f: &Fixture) -> WorkId {
    let png = noise_png();
    let upload = begin(f, &png, None).await;
    let landed = send(
        f,
        &f.owner,
        "PUT",
        &format!("/photos/uploads/{}", upload.id),
        None,
        png,
    )
    .await;
    assert_eq!(landed.status(), StatusCode::CREATED);
    let body: serde_json::Value = serde_json::from_slice(
        &to_bytes(landed.into_body(), usize::MAX)
            .await
            .expect("body"),
    )
    .expect("json");
    WorkId::from_uuid(uuid::Uuid::parse_str(body["workId"].as_str().expect("id")).expect("uuid"))
}

/// `uri` as the owner, with `accept`; the status, the type and the
/// picture's size when it's one the image crate reads.
async fn picture(
    f: &Fixture,
    uri: &str,
    accept: Option<&str>,
) -> (StatusCode, String, Option<(u32, u32)>) {
    let mut request = Request::builder()
        .uri(uri)
        .header(header::AUTHORIZATION, super::photos::bearer(&f.owner));
    if let Some(accept) = accept {
        request = request.header(header::ACCEPT, accept);
    }
    let response = f
        .app
        .clone()
        .oneshot(request.body(Body::empty()).expect("request"))
        .await
        .expect("response");
    let status = response.status();
    let mime = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let size = image::load_from_memory(&bytes)
        .ok()
        .map(|picture| (picture.width(), picture.height()));
    (status, mime, size)
}

fn half_turned() -> PhotoEditRecipe {
    let mut recipe = PhotoEditRecipe {
        rotate: 1,
        crop: Some(PhotoCrop {
            x: 0.0,
            y: 0.0,
            width: 0.5,
            height: 1.0,
        }),
        ..PhotoEditRecipe::default()
    };
    recipe.adjustments.saturation = -1.0;
    recipe
}

#[tokio::test]
async fn an_edit_is_rendered_served_and_its_files_queued_when_reverted() {
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let work = land(&f).await;
    assert_eq!(
        Deriver::new(ingest.clone(), "/bin/false".into())
            .run_once()
            .await,
        1
    );
    let original_hash = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .and_then(|a| a.thumbhash);

    let (_wake, woken) = noflex_graphql::PhotoEditWake::channel();
    let renderer = EditRenderer::new(ingest, woken);
    let mut recipe = half_turned();
    f.store
        .save_photo_edit(work, &recipe, OffsetDateTime::now_utc())
        .await
        .expect("save");
    assert_eq!(renderer.run_once().await, 1);
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    let edit = asset.edit.expect("edit");
    assert_eq!(edit.state, PhotoEditState::Ready);
    let rendition = edit.rendition.expect("made");
    assert_eq!((rendition.width, rendition.height), (150, 300));
    assert_ne!(Some(&rendition.thumbhash), original_hash.as_ref());

    let url = |picture: &str| {
        format!(
            "/photos/assets/{work}/{}",
            rendition_file(rendition.media_file_id, picture)
        )
    };
    let (status, mime, size) = picture(&f, &url("full"), None).await;
    assert_eq!(
        (status, mime.as_str(), size),
        (StatusCode::OK, "image/jpeg", Some((150, 300)))
    );
    let (status, mime, size) = picture(&f, &url("thumb"), None).await;
    assert_eq!(
        (status, mime.as_str(), size),
        (StatusCode::OK, "image/jpeg", Some((150, 300)))
    );
    let made_avif = f
        .store
        .photo_derivative(
            work,
            PhotoDerivativeKind::EditedThumb,
            PhotoImageFormat::Avif,
        )
        .await
        .expect("avif")
        .is_some();
    let (status, mime, _) = picture(&f, &url("preview"), Some("image/avif,*/*")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        mime,
        if made_avif {
            "image/avif"
        } else {
            "image/jpeg"
        },
        "AVIF when it's asked for and made"
    );
    let full = send(&f, &f.owner, "GET", &url("full"), None, Vec::new()).await;
    let jpeg = to_bytes(full.into_body(), usize::MAX).await.expect("body");
    let grey = image::load_from_memory(&jpeg).expect("jpeg").to_rgb8();
    assert!(
        grey.pixels()
            .all(|p| p.0[0].abs_diff(p.0[1]) <= 3 && p.0[1].abs_diff(p.0[2]) <= 3),
        "black and white"
    );
    for stranger in [&f.other, &f.admin] {
        assert_eq!(
            send(&f, stranger, "GET", &url("thumb"), None, Vec::new())
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    let (status, _, _) = picture(
        &f,
        &format!(
            "/photos/assets/{work}/{}",
            rendition_file(noflex_core::MediaFileId::new(), "thumb")
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "only the picture shown");
    let (status, _, size) = picture(&f, &format!("/photos/assets/{work}/original"), None).await;
    assert_eq!(
        (status, size),
        (StatusCode::OK, Some((300, 300))),
        "untouched"
    );

    // Saved again: a new picture under new names, the old one's queued.
    let first: Vec<String> = f
        .store
        .photo_asset_files(work)
        .await
        .expect("files")
        .paths()
        .filter(|p| p.contains("edited"))
        .map(String::from)
        .collect();
    recipe.rotate = 0;
    f.store
        .save_photo_edit(work, &recipe, OffsetDateTime::now_utc())
        .await
        .expect("again");
    assert_eq!(renderer.run_once().await, 1);
    let (status, _, _) = picture(&f, &url("thumb"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the old picture's gone");
    let queued = f.store.photo_file_removals(500).await.expect("queued");
    assert!(first.iter().all(|path| queued.contains(path)));

    f.store
        .revert_photo_edit(work)
        .await
        .expect("revert")
        .expect("had one");
    let files = f.store.photo_asset_files(work).await.expect("files");
    assert!(files.paths().all(|p| !p.contains("edited")));
    let queued = f.store.photo_file_removals(500).await.expect("queued");
    assert_eq!(
        queued.iter().filter(|p| p.contains("edited")).count(),
        first.len() * 2,
        "both renders' files wait to be removed"
    );
    let (status, _, size) = picture(&f, &format!("/photos/assets/{work}/thumb"), None).await;
    assert_eq!((status, size), (StatusCode::OK, Some((300, 300))));
}

#[tokio::test]
async fn an_edit_renders_from_the_optimized_copy_once_the_original_is_gone() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let work = land(&f).await;
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    assert_eq!(
        optimizer
            .discard_due(OffsetDateTime::now_utc() + Duration::days(31))
            .await,
        1
    );
    let files = f.store.photo_files(work).await.expect("files");
    assert!(files.iter().all(|f| f.origin != PhotoFileOrigin::Upload));

    let (_wake, woken) = noflex_graphql::PhotoEditWake::channel();
    let renderer = EditRenderer::new(ingest, woken);
    f.store
        .save_photo_edit(work, &half_turned(), OffsetDateTime::now_utc())
        .await
        .expect("save");
    assert_eq!(renderer.run_once().await, 1);
    let rendition = f
        .store
        .get_photo_edit(work)
        .await
        .expect("edit")
        .and_then(|edit| edit.rendition)
        .expect("made from the copy");
    assert_eq!((rendition.width, rendition.height), (150, 300));
    let (status, mime, _) = picture(
        &f,
        &format!(
            "/photos/assets/{work}/{}",
            rendition_file(rendition.media_file_id, "thumb")
        ),
        Some("image/avif,*/*"),
    )
    .await;
    assert_eq!((status, mime.as_str()), (StatusCode::OK, "image/avif"));
}
