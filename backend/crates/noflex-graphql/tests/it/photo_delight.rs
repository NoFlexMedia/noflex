// SPDX-License-Identifier: AGPL-3.0-only

//! Photo edits and memories through the API.

use std::sync::Arc;

use noflex_core::{EditionId, LibraryId, MediaFileId, WorkId};
use noflex_graphql::{SchemaContext, build_schema};
use noflex_storage::{
    Derivation, EditRender, Edition, MediaFile, PhotoDerivative, PhotoDerivativeKind,
    PhotoImageFormat, Storage,
};
use noflex_storage_turso::TursoStore;
use serde_json::json;
use time::{OffsetDateTime, macros::datetime};

use super::photos::{CREATE, land, run, user};

/// A video landed beside the stills, as its upload would land it.
async fn land_video(store: &dyn Storage, library: LibraryId) -> WorkId {
    use noflex_storage::{NewPhotoAsset, PhotoMedia, PhotoUpload};
    let checksum = "ab".repeat(32);
    let upload = PhotoUpload {
        id: MediaFileId::new(),
        library_id: library,
        file_name: "clip.mp4".into(),
        size_bytes: 10,
        checksum: checksum.clone(),
        device_asset_id: None,
        fidelity: None,
        taken_at_hint: None,
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let still = store
        .get_photo_asset(land(store, library, 99, datetime!(2020-01-01 00:00 UTC)).await)
        .await
        .expect("read")
        .expect("landed");
    let original = store
        .photo_original_file(still.work_id)
        .await
        .expect("file")
        .expect("kept");
    let work = store
        .get_work(still.work_id)
        .await
        .expect("work")
        .expect("there");
    let mut new = NewPhotoAsset {
        work: noflex_storage::Work {
            id: WorkId::new(),
            ..work
        },
        edition: Edition {
            chapters_source: Default::default(),
            id: EditionId::new(),
            work_id: WorkId::new(),
            name: "Original".into(),
            runtime_ms: None,
            chapters: Vec::new(),
        },
        media_file: MediaFile {
            id: upload.id,
            path: format!("/photos/{}", upload.id),
            ..original
        },
        asset: still,
        mime: "video/mp4".into(),
    };
    new.edition.work_id = new.work.id;
    new.media_file.edition_id = new.edition.id;
    new.asset.work_id = new.work.id;
    new.asset.media = PhotoMedia::Video;
    new.asset.checksum = checksum;
    store
        .commit_photo_upload(upload.id, &new)
        .await
        .expect("commit");
    new.work.id
}

#[tokio::test]
async fn an_edit_shows_in_place_of_the_original_until_reverted() {
    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    let owner = user("owner", false);
    let other = user("other", true);
    store.upsert_user(&owner).await.expect("owner");
    store.upsert_user(&other).await.expect("other");
    let store: Arc<dyn Storage> = Arc::new(store);
    store
        .set_photo_policy(&noflex_storage::PhotoPolicy {
            can_create_library: true,
            ..noflex_storage::PhotoPolicy::default_for(owner.id)
        })
        .await
        .expect("policy");
    let schema = build_schema(SchemaContext::new(store.clone()));
    let created = run(&schema, &owner, CREATE).await.expect("library");
    let library = LibraryId::from_uuid(
        uuid::Uuid::parse_str(created["createPhotoLibrary"]["libraryId"].as_str().unwrap())
            .unwrap(),
    );
    run(&schema, &other, CREATE).await.expect("their own");
    let work = land(store.as_ref(), library, 1, datetime!(2024-05-01 12:00 UTC)).await;
    store
        .record_photo_derivation(
            work,
            noflex_storage::SealedUnder::Plain,
            &Derivation::Made {
                thumbhash: vec![1, 1],
                derivatives: Vec::new(),
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("pictures");

    const ASSET: &str = "thumbUrl previewUrl posterUrl originalPreviewUrl thumbhash aspectRatio \
        edit { state savedAt editedUrl trimmedUrl recipe { rotate straighten crop { x y width height } adjustments { exposure warmth } filter } }";
    let save = |recipe: &str| {
        format!(r#"mutation {{ savePhotoEdit(workId: "{work}", recipe: {recipe}) {{ {ASSET} }} }}"#)
    };
    let recipe = r#"{ rotate: 1, straighten: 4.5, crop: { x: 0.1, y: 0.2, width: 0.5, height: 0.6 }, adjustments: { exposure: 0.25, warmth: -0.1 }, filter: "warm" }"#;
    let saved = run(&schema, &owner, save(recipe)).await.expect("save");
    let asset = &saved["savePhotoEdit"];
    assert_eq!(asset["edit"]["state"], "PENDING");
    assert_eq!(asset["edit"]["recipe"]["rotate"], 1);
    assert_eq!(asset["edit"]["recipe"]["adjustments"]["exposure"], 0.25);
    assert_eq!(asset["edit"]["recipe"]["adjustments"]["warmth"], -0.1);
    assert_eq!(asset["edit"]["recipe"]["filter"], "warm");
    assert!(asset["edit"]["editedUrl"].is_null(), "nothing made yet");
    assert_eq!(
        unversioned(&asset["thumbUrl"]),
        format!("/photos/assets/{work}/thumb"),
        "the original shows until the edit's picture is made"
    );
    let before = asset["thumbUrl"].clone();

    let refused = run(&schema, &owner, save(r#"{ adjustments: { exposure: 2 } }"#))
        .await
        .expect_err("out of range");
    assert!(refused.contains("-1 to 1"), "{refused}");
    let refused = run(
        &schema,
        &owner,
        save(r#"{ trim: { startMs: 0, endMs: 10 } }"#),
    )
    .await
    .expect_err("a still isn't trimmed");
    assert!(refused.contains("video"), "{refused}");
    let refused = run(&schema, &other, save(recipe))
        .await
        .expect_err("someone else's photo");
    assert!(refused.contains("not found"), "{refused}");

    // The renderer's work, as it records it.
    let edit = store
        .get_photo_edit(work)
        .await
        .expect("edit")
        .expect("saved");
    let edition = Edition {
        chapters_source: Default::default(),
        id: EditionId::new(),
        work_id: work,
        name: "Edited".into(),
        runtime_ms: None,
        chapters: Vec::new(),
    };
    let rendition = MediaFileId::new();
    let media_file = MediaFile {
        id: rendition,
        edition_id: edition.id,
        path: format!("/photos/edited/{work}/{rendition}"),
        part_index: 0,
        size_bytes: 1000,
        mtime: OffsetDateTime::now_utc(),
        container: Some("jpg".into()),
        probe: json!({}).into(),
        subtitle_tracks: Vec::new(),
    };
    assert!(
        store
            .record_photo_edit_render(
                work,
                edit.revision,
                noflex_storage::SealedUnder::Plain,
                &EditRender::Made {
                    edition,
                    media_file,
                    derivatives: vec![PhotoDerivative {
                        work_id: work,
                        kind: PhotoDerivativeKind::EditedThumb,
                        format: PhotoImageFormat::Jpeg,
                        path: format!("/photos/derived/{work}-edited-{rendition}-thumb.jpeg"),
                        width: 320,
                        height: 640,
                        size_bytes: 10,
                    }],
                    width: 1500,
                    height: 3000,
                    thumbhash: vec![2, 2],
                },
            )
            .await
            .expect("record")
    );
    let shown = run(
        &schema,
        &owner,
        format!(r#"{{ photoAsset(workId: "{work}") {{ {ASSET} }} }}"#),
    )
    .await
    .expect("asset");
    let asset = &shown["photoAsset"];
    assert_eq!(asset["edit"]["state"], "READY");
    assert_eq!(
        unversioned(&asset["thumbUrl"]),
        format!("/photos/assets/{work}/edited/{rendition}/thumb")
    );
    assert_eq!(
        unversioned(&asset["previewUrl"]),
        format!("/photos/assets/{work}/edited/{rendition}/preview")
    );
    let version = |url: &serde_json::Value| {
        url.as_str()
            .unwrap()
            .split_once("?v=")
            .unwrap()
            .1
            .to_string()
    };
    assert_ne!(
        version(&asset["thumbUrl"]),
        version(&before),
        "the owner's URLs name what they serve, so a new picture is a new version"
    );
    assert_eq!(version(&asset["thumbUrl"]), version(&asset["previewUrl"]));
    assert_eq!(
        asset["posterUrl"], asset["previewUrl"],
        "a still's poster is its preview"
    );
    assert_eq!(
        unversioned(&asset["originalPreviewUrl"]),
        format!("/photos/assets/{work}/preview"),
        "the editor starts from the original"
    );
    assert_eq!(
        asset["edit"]["editedUrl"],
        format!("/photos/assets/{work}/edited/{rendition}/full")
    );
    assert_eq!(asset["aspectRatio"], 0.5, "cropped and turned");
    assert_eq!(asset["thumbhash"], "AgI=");
    let month = run(
        &schema,
        &owner,
        r#"{ photoMonth(month: "2024-05") { thumbUrl } }"#,
    )
    .await
    .expect("month");
    assert_eq!(month["photoMonth"][0]["thumbUrl"], asset["thumbUrl"]);

    let reverted = run(
        &schema,
        &owner,
        format!(r#"mutation {{ revertPhotoEdit(workId: "{work}") {{ {ASSET} }} }}"#),
    )
    .await
    .expect("revert");
    let asset = &reverted["revertPhotoEdit"];
    assert!(asset["edit"].is_null());
    assert_eq!(
        unversioned(&asset["thumbUrl"]),
        format!("/photos/assets/{work}/thumb")
    );
    assert_eq!(asset["aspectRatio"], 0.75, "back as it was taken");
    let files = store.photo_asset_files(work).await.expect("files");
    assert_eq!((files.media.len(), files.derivatives.len()), (1, 0));

    // A recipe that changes nothing is a revert.
    run(&schema, &owner, save(recipe)).await.expect("again");
    let unchanged = run(
        &schema,
        &owner,
        save("{ crop: { x: 0, y: 0, width: 1, height: 1 } }"),
    )
    .await
    .expect("nothing");
    assert!(unchanged["savePhotoEdit"]["edit"].is_null());

    // A photo in the Locked Folder isn't edited.
    let hidden = land(store.as_ref(), library, 7, datetime!(2024-05-02 12:00 UTC)).await;
    let moves: Vec<_> = store
        .photo_asset_files(hidden)
        .await
        .expect("files")
        .paths()
        .map(|from| noflex_storage::ResealedFile {
            from: from.to_string(),
            to: format!("{from}.locked"),
        })
        .collect();
    store
        .create_photo_locked_folder(library, b"wrapped", &[7; 32], OffsetDateTime::now_utc())
        .await
        .expect("folder");
    store
        .move_photo_asset(hidden, noflex_storage::SealedUnder::Folder([7; 32]), &moves)
        .await
        .expect("lock it");
    let refused = run(
        &schema,
        &owner,
        format!(r#"mutation {{ savePhotoEdit(workId: "{hidden}", recipe: {{ rotate: 1 }}) {{ workId }} }}"#),
    )
    .await
    .expect_err("locked");
    assert!(refused.contains("Locked Folder"), "{refused}");

    let video = land_video(store.as_ref(), library).await;
    let trimmed = run(
        &schema,
        &owner,
        format!(
            r#"mutation {{ savePhotoEdit(workId: "{video}", recipe: {{ trim: {{ startMs: 1500, endMs: 4000 }} }}) {{ edit {{ state trimmedUrl recipe {{ trim {{ startMs endMs }} }} }} }} }}"#
        ),
    )
    .await
    .expect("trim");
    let edit = &trimmed["savePhotoEdit"]["edit"];
    assert_eq!(edit["state"], "READY", "a trim applies as it plays");
    assert_eq!(
        edit["recipe"]["trim"],
        json!({ "startMs": 1500, "endMs": 4000 })
    );
    assert!(
        edit["trimmedUrl"]
            .as_str()
            .is_some_and(|url| url.starts_with(&format!("/photos/assets/{video}/trimmed/")))
    );
    let refused = run(
        &schema,
        &owner,
        format!(r#"mutation {{ savePhotoEdit(workId: "{video}", recipe: {{ rotate: 1 }}) {{ workId }} }}"#),
    )
    .await
    .expect_err("a video's edit is a trim");
    assert!(refused.contains("trim"), "{refused}");
}

#[tokio::test]
async fn memories_look_back_and_can_be_hidden() {
    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    let owner = user("owner", true);
    store.upsert_user(&owner).await.expect("owner");
    let store: Arc<dyn Storage> = Arc::new(store);
    let schema = build_schema(SchemaContext::new(store.clone()));
    let none = run(&schema, &owner, "{ photoMemories { id } }")
        .await
        .expect("no library");
    assert_eq!(none["photoMemories"], json!([]));
    let created = run(&schema, &owner, CREATE).await.expect("library");
    let library = LibraryId::from_uuid(
        uuid::Uuid::parse_str(created["createPhotoLibrary"]["libraryId"].as_str().unwrap())
            .unwrap(),
    );
    let earlier = [
        datetime!(2025-12-04 12:00 UTC),
        datetime!(2023-12-07 12:00 UTC),
        datetime!(2019-12-01 12:00 UTC), // too far from the 5th
    ];
    let mut landed = Vec::new();
    for (seed, taken) in (10u8..).zip(earlier) {
        landed.push(land(store.as_ref(), library, seed, taken).await);
    }
    const MEMORIES: &str = r#"{ photoMemories(today: "2026-12-05") { id kind title from to cover { workId } assets { workId } } }"#;
    let memories = run(&schema, &owner, MEMORIES).await.expect("memories");
    assert_eq!(
        memories["photoMemories"],
        json!([{
            "id": "on-this-day:2026-12-05",
            "kind": "ON_THIS_DAY",
            "title": "On this day",
            "from": "2023-12-07",
            "to": "2025-12-04",
            "cover": { "workId": landed[0].to_string() },
            "assets": [{ "workId": landed[1].to_string() }, { "workId": landed[0].to_string() }],
        }])
    );
    assert!(
        run(
            &schema,
            &owner,
            r#"{ photoMemories(today: "5 Dec") { id } }"#
        )
        .await
        .is_err()
    );
    let hidden = run(
        &schema,
        &owner,
        r#"mutation { dismissPhotoMemory(id: "on-this-day:2026-12-05") }"#,
    )
    .await
    .expect("hide");
    assert_eq!(hidden["dismissPhotoMemory"], "on-this-day:2026-12-05");
    let memories = run(&schema, &owner, MEMORIES).await.expect("memories");
    assert_eq!(memories["photoMemories"], json!([]));
    let tomorrow = run(
        &schema,
        &owner,
        r#"{ photoMemories(today: "2026-12-06") { id } }"#,
    )
    .await
    .expect("tomorrow");
    assert_eq!(
        tomorrow["photoMemories"][0]["id"], "on-this-day:2026-12-06",
        "hidden for the day it was for"
    );
}

/// `url` without the version its owner's copy carries.
fn unversioned(url: &serde_json::Value) -> String {
    let url = url.as_str().expect("a URL");
    url.split_once("?v=")
        .map_or(url, |(path, _)| path)
        .to_string()
}
