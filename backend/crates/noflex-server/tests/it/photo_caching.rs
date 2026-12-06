// SPDX-License-Identifier: AGPL-3.0-only

//! How long a client keeps a photo's bytes: its owner's versioned URLs for
//! good, everyone else's only while asking again finds they may.

use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use noflex_core::{AlbumId, WorkId};
use noflex_server::photos::{Deriver, Ingest, PhotoKeys};
use noflex_storage::{
    AlbumMember, AlbumRole, PhotoAlbum, PhotoDerivativeKind, PhotoImageFormat, domain::User,
    photo_versions::photo_url_version,
};
use time::OffsetDateTime;
use tower::ServiceExt as _;

use super::{
    photo_saver::upload,
    photos::{Fixture, bearer, fixture, noise_png},
};

const FOR_GOOD: &str = "private, max-age=31536000, immutable";
const UNTIL_ASKED: &str = "private, no-cache";

async fn get(f: &Fixture, uri: &str, who: &User) -> axum::response::Response {
    f.app
        .clone()
        .oneshot(
            Request::builder()
                .uri(uri)
                .header(header::AUTHORIZATION, bearer(who))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response")
}

/// How `who` may keep `uri`, which must serve.
async fn kept(f: &Fixture, uri: &str, who: &User) -> String {
    let response = get(f, uri, who).await;
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    assert!(response.headers().contains_key(header::ETAG), "{uri}");
    response.headers()[header::CACHE_CONTROL]
        .to_str()
        .expect("text")
        .to_string()
}

async fn version(f: &Fixture, work: WorkId) -> String {
    let paths = f.store.photo_stored_paths(&[work]).await.expect("paths");
    photo_url_version(paths.iter().map(|(_, path)| path.as_str())).expect("a version")
}

#[tokio::test]
async fn an_owners_versioned_urls_are_kept_for_good_and_no_one_elses() {
    let f = fixture().await;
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
    let (_, work) = upload(&f, "noise.png", &noise_png()).await;
    Deriver::new(ingest.clone(), "/bin/false".into())
        .run_once()
        .await;
    let v = version(&f, work).await;

    for file in ["thumb", "preview", "original"] {
        let base = format!("/photos/assets/{work}/{file}");
        assert_eq!(kept(&f, &format!("{base}?v={v}"), &f.owner).await, FOR_GOOD);
        assert_eq!(kept(&f, &base, &f.owner).await, UNTIL_ASKED, "no version");
        assert_eq!(
            kept(&f, &format!("{base}?v=0000000000000000"), &f.owner).await,
            UNTIL_ASKED,
            "another version"
        );
    }

    // An album's member keeps it only until asking again, version or not,
    // so taking it back stops a kept copy being shown.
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
    let thumb = format!("/photos/assets/{work}/thumb?v={v}");
    assert_eq!(kept(&f, &thumb, &f.other).await, UNTIL_ASKED);

    // A thumbnail made again is a new version; the old one is asked after.
    let made = f
        .store
        .photo_derivative(work, PhotoDerivativeKind::Thumb, PhotoImageFormat::Jpeg)
        .await
        .expect("thumb")
        .expect("made");
    let again = made.path.replace(".sealed", "-again.sealed");
    std::fs::copy(&made.path, &again).expect("copy");
    let sealed = ingest
        .library_key(f.library)
        .await
        .expect("key")
        .sealed_under();
    f.store
        .record_photo_derivative(
            &noflex_storage::PhotoDerivative {
                path: again,
                ..made
            },
            sealed,
        )
        .await
        .expect("record");
    let newer = version(&f, work).await;
    assert_ne!(newer, v);
    assert_eq!(kept(&f, &thumb, &f.owner).await, UNTIL_ASKED);
    assert_eq!(
        kept(
            &f,
            &format!("/photos/assets/{work}/thumb?v={newer}"),
            &f.owner
        )
        .await,
        FOR_GOOD
    );
}
