// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashMap, io::Cursor, sync::Arc};

use axum::{body::to_bytes, http::StatusCode};
use noflex_core::{AlbumId, SessionId, UserId, WorkId};
use noflex_graphql::photos::{PhotoCaller, PhotoVaultService};
use noflex_plugin_host::{
    BackgroundTaskHandle, BackgroundTaskKind, PluginId, PressureHandle,
    media::{MediaError, MediaService, PhotoPixelFormat, PhotoPreviewRequest},
};
use noflex_server::{
    photos::{Deriver, EditRenderer, Ingest, PhotoKeys, PhotoVault},
    plugin_media::ServerPluginMedia,
};
use noflex_storage::{
    AlbumMember, AlbumRole, FileForm, PhotoAlbum, PhotoChange, PhotoCrop, PhotoDerivativeKind,
    PhotoEditRecipe, PhotoImageFormat,
};
use time::OffsetDateTime;

use super::photos::{Fixture, begin, fixture, jwt, send};

const REQUEST: PhotoPreviewRequest = PhotoPreviewRequest {
    width: 16,
    height: 8,
    format: PhotoPixelFormat::Rgb24,
};

async fn ingest(f: &Fixture) -> Arc<Ingest> {
    let keys = Arc::new(
        PhotoKeys::open(f.dir.path(), f.store.clone())
            .await
            .unwrap(),
    );
    Arc::new(
        Ingest::new(f.store.clone(), keys, f.dir.path().join("photos")).with_tools(
            f.dir.path().join("no-ffmpeg"),
            f.dir.path().join("no-ffprobe"),
        ),
    )
}

async fn land(f: &Fixture) -> WorkId {
    let picture = image::RgbImage::from_fn(32, 32, |x, _| {
        image::Rgb(if x < 16 { [255, 0, 0] } else { [0, 0, 255] })
    });
    let mut png = Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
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
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(landed.into_body(), usize::MAX).await.unwrap()).unwrap();
    serde_json::from_value(body["workId"].clone()).unwrap()
}

fn service(f: &Fixture, plugin: &PluginId) -> ServerPluginMedia {
    ServerPluginMedia::new(
        f.store.clone(),
        HashMap::from([(plugin.0.clone(), vec![f.library])]),
        f.dir.path().join("no-ffmpeg"),
        PressureHandle::unmonitored(),
    )
}

async fn derive(ingest: &Arc<Ingest>) {
    assert_eq!(
        Deriver::new(ingest.clone(), ingest.ffmpeg().to_owned())
            .run_once()
            .await,
        1
    );
}

#[tokio::test]
async fn photos_require_an_exact_grant_and_live_owner_outside_trash_and_locked_folder() {
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let work = land(&f).await;
    let plugin = PluginId("preview".into());
    let ungranted = PluginId("ungranted".into());
    let service = service(&f, &plugin);
    let owner = f.owner.id;
    assert_eq!(
        service.photo_preview(&plugin, owner, work, REQUEST).await,
        Err(MediaError::Denied)
    );
    let service = service.with_photo_previews(
        ingest.clone(),
        HashMap::from([
            (plugin.0.clone(), vec![owner, f.other.id, f.admin.id]),
            ("*".into(), vec![owner]),
        ]),
    );
    assert_eq!(
        service.photo_preview(&plugin, owner, work, REQUEST).await,
        Err(MediaError::Unavailable)
    );
    derive(&ingest).await;

    let now = OffsetDateTime::now_utc();
    let album = PhotoAlbum {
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
    };
    f.store.create_photo_album(&album).await.unwrap();
    f.store
        .add_photo_album_items(album.id, owner, &[work], now)
        .await
        .unwrap();
    f.store
        .set_photo_album_member(&AlbumMember {
            album_id: album.id,
            user_id: f.other.id,
            role: AlbumRole::Viewer,
            added_at: now,
        })
        .await
        .unwrap();
    assert_eq!(
        send(
            &f,
            &f.other,
            "GET",
            &format!("/photos/assets/{work}/thumb"),
            None,
            Vec::new()
        )
        .await
        .status(),
        StatusCode::OK
    );
    for (who, caller) in [
        (&plugin, f.other.id),
        (&plugin, f.admin.id),
        (&ungranted, owner),
        (&plugin, UserId::new()),
    ] {
        assert_eq!(
            service.photo_preview(who, caller, work, REQUEST).await,
            Err(MediaError::Denied)
        );
    }

    let original = f.store.photo_original_file(work).await.unwrap().unwrap();
    assert_eq!(
        service.info(&plugin, owner, original.id).await,
        Err(MediaError::Denied)
    );
    let preview = f
        .store
        .photo_derivative(work, PhotoDerivativeKind::Preview, PhotoImageFormat::Jpeg)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(FileForm::of(&preview.path), FileForm::Sealed);
    let oversized = PhotoPreviewRequest {
        width: 1025,
        ..REQUEST
    };
    assert_eq!(
        service.photo_preview(&plugin, owner, work, oversized).await,
        Err(MediaError::BadInput)
    );
    let pixels = service
        .photo_preview(&plugin, owner, work, REQUEST)
        .await
        .unwrap();
    assert_eq!(pixels.len(), REQUEST.output_len().unwrap());
    assert!(pixels[0] > 240 && pixels[2] < 16);
    assert!(pixels[45] < 16 && pixels[47] > 240);

    f.store
        .change_photo_assets(owner, &[work], &PhotoChange::Trash(now))
        .await
        .unwrap();
    assert_eq!(
        service.photo_preview(&plugin, owner, work, REQUEST).await,
        Err(MediaError::Denied)
    );
    f.store
        .change_photo_assets(owner, &[work], &PhotoChange::Restore)
        .await
        .unwrap();

    let caller = PhotoCaller {
        user: owner,
        session: Some(SessionId::from_uuid(owner.into_uuid())),
        library: f.library,
    };
    let vault = PhotoVault::new(
        f.store.clone(),
        jwt(),
        ingest,
        BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoImports),
    );
    vault
        .set_up_locked_folder(caller, "a test passphrase")
        .await
        .unwrap();
    assert_eq!(
        vault.move_photos(caller, &[work], true).await.unwrap(),
        [work]
    );
    assert!(vault.locked_folder_unlocked_until(caller).is_some());
    assert_eq!(
        service.photo_preview(&plugin, owner, work, REQUEST).await,
        Err(MediaError::Denied)
    );
}

#[tokio::test]
async fn photos_use_only_the_current_ready_edited_preview() {
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let work = land(&f).await;
    derive(&ingest).await;
    let plugin = PluginId("preview".into());
    let owner = f.owner.id;
    let service = service(&f, &plugin).with_photo_previews(
        ingest.clone(),
        HashMap::from([(plugin.0.clone(), vec![owner])]),
    );
    let request = PhotoPreviewRequest {
        format: PhotoPixelFormat::Rgba,
        ..REQUEST
    };
    let mut crop = PhotoCrop {
        x: 0.5,
        y: 0.0,
        width: 0.5,
        height: 1.0,
    };
    let save = |crop| PhotoEditRecipe {
        crop: Some(crop),
        ..Default::default()
    };
    f.store
        .save_photo_edit(work, &save(crop), OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert_eq!(
        service.photo_preview(&plugin, owner, work, request).await,
        Err(MediaError::Unavailable)
    );
    let (_wake, woken) = noflex_graphql::PhotoEditWake::channel();
    let renderer = EditRenderer::new(ingest.clone(), woken);
    assert_eq!(renderer.run_once().await, 1);
    let pixels = service
        .photo_preview(&plugin, owner, work, request)
        .await
        .unwrap();
    assert_eq!(pixels.len(), request.output_len().unwrap());
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] < 16 && p[2] > 240 && p[3] == 255)
    );

    let edited = f
        .store
        .photo_derivative(
            work,
            PhotoDerivativeKind::EditedPreview,
            PhotoImageFormat::Jpeg,
        )
        .await
        .unwrap()
        .unwrap();
    #[cfg(unix)]
    {
        let outside = f.dir.path().join("outside.jpg.sealed");
        std::fs::rename(&edited.path, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, &edited.path).unwrap();
        assert_eq!(
            service.photo_preview(&plugin, owner, work, request).await,
            Err(MediaError::Unavailable)
        );
        std::fs::remove_file(&edited.path).unwrap();
        std::fs::rename(outside, &edited.path).unwrap();
    }
    crop.x = 0.0;
    let pending = f
        .store
        .save_photo_edit(work, &save(crop), OffsetDateTime::now_utc())
        .await
        .unwrap();
    assert!(pending.rendition.is_some());
    assert_eq!(
        service.photo_preview(&plugin, owner, work, request).await,
        Err(MediaError::Unavailable)
    );
    assert_eq!(renderer.run_once().await, 1);
    let pixels = service
        .photo_preview(&plugin, owner, work, request)
        .await
        .unwrap();
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] > 240 && p[2] < 16 && p[3] == 255)
    );
    let key = ingest.library_key(f.library).await.unwrap();
    f.store
        .record_photo_derivative(&edited, key.sealed_under())
        .await
        .unwrap();
    assert_eq!(
        service.photo_preview(&plugin, owner, work, request).await,
        Err(MediaError::Denied)
    );
}
