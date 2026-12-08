// SPDX-License-Identifier: AGPL-3.0-only
//
// Conformance checks for photo edits and the reads memories pick from.

use noflex_core::{EditionId, MediaFileId, WorkId};
use time::{Duration, OffsetDateTime, macros::datetime};

use super::{
    asset_from, make_media, make_photo_library, make_upload, make_user,
    photo_vault::{FOLDER, moves_of, set_up_folder},
};
use crate::{
    StorageError,
    domain::Edition,
    photo_edits::{EditRender, PhotoCrop, PhotoEditRecipe, PhotoEditState, PhotoTrim},
    photo_locked::SealedUnder,
    photo_saver::PhotoImageFormat,
    photos::{NewPhotoAsset, PhotoDerivative, PhotoDerivativeKind, PhotoMedia},
    store::Storage,
};

async fn land<S: Storage + ?Sized>(
    store: &S,
    owner: noflex_core::UserId,
    library: noflex_core::LibraryId,
    seed: u8,
    taken: OffsetDateTime,
    media: PhotoMedia,
) -> NewPhotoAsset {
    let upload = make_upload(library, seed, 100);
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let mut new = asset_from(owner, &upload, 100);
    new.asset.taken_at = taken;
    new.asset.media = media;
    new.asset.taken_month = format!("{}-{:02}", taken.year(), u8::from(taken.month()));
    store
        .commit_photo_upload(upload.id, &new)
        .await
        .expect("commit");
    new
}

fn rendered(work: WorkId, size_bytes: u64) -> (EditRender, MediaFileId) {
    let edition = Edition {
        chapters_source: Default::default(),
        id: EditionId::new(),
        work_id: work,
        name: "Edited".into(),
        runtime_ms: None,
        chapters: Vec::new(),
    };
    let id = MediaFileId::new();
    let mut media_file = make_media(
        edition.id,
        &format!("/photos/edited/{work}/{id}"),
        OffsetDateTime::now_utc(),
    );
    media_file.id = id;
    media_file.size_bytes = size_bytes;
    let derivatives = [
        PhotoDerivativeKind::EditedThumb,
        PhotoDerivativeKind::EditedPreview,
    ]
    .into_iter()
    .flat_map(|kind| {
        [PhotoImageFormat::Jpeg, PhotoImageFormat::Avif].map(|format| PhotoDerivative {
            work_id: work,
            kind,
            format,
            path: format!("/photos/derived/{work}-edited-{id}-{kind:?}.{format:?}"),
            width: 64,
            height: 48,
            size_bytes: 10,
        })
    })
    .collect();
    (
        EditRender::Made {
            edition,
            media_file,
            derivatives,
            width: 3000,
            height: 2000,
            thumbhash: vec![7, 7],
        },
        id,
    )
}

pub(super) async fn photo_edits_save_render_and_revert<S: Storage + ?Sized>(store: &S) {
    let owner = make_user("photo-edit-owner", false);
    store.upsert_user(&owner).await.expect("owner");
    let (library, photos) = make_photo_library(owner.id, "Edited Photos");
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    let still = land(
        store,
        owner.id,
        library.id,
        40,
        datetime!(2024-03-01 12:00 UTC),
        PhotoMedia::Still,
    )
    .await;
    let video = land(
        store,
        owner.id,
        library.id,
        41,
        datetime!(2024-03-02 12:00 UTC),
        PhotoMedia::Video,
    )
    .await;
    let work = still.work.id;
    let before = store.photo_usage(library.id).await.expect("usage");

    let mut recipe = PhotoEditRecipe {
        rotate: 1,
        crop: Some(PhotoCrop {
            x: 0.1,
            y: 0.1,
            width: 0.5,
            height: 0.5,
        }),
        ..PhotoEditRecipe::default()
    };
    let first = store
        .save_photo_edit(work, &recipe, datetime!(2026-01-01 10:00 UTC))
        .await
        .expect("save");
    assert_eq!(first.state, PhotoEditState::Pending);
    assert_eq!(first.recipe, recipe);
    assert!(first.rendition.is_none());
    let trim = PhotoEditRecipe {
        trim: Some(PhotoTrim {
            start_ms: 1000,
            end_ms: Some(4000),
        }),
        ..PhotoEditRecipe::default()
    };
    let trimmed = store
        .save_photo_edit(video.work.id, &trim, datetime!(2026-01-01 10:00 UTC))
        .await
        .expect("trim");
    assert_eq!(
        trimmed.state,
        PhotoEditState::Ready,
        "a trim applies as it plays"
    );
    let waiting = store
        .photo_edits_to_render(100, None)
        .await
        .expect("to render");
    assert!(waiting.iter().any(|e| e.work_id == work));
    assert!(waiting.iter().all(|e| e.work_id != video.work.id));
    assert!(matches!(
        store
            .save_photo_edit(WorkId::new(), &recipe, OffsetDateTime::now_utc())
            .await,
        Err(StorageError::NotFound)
    ));

    let (made, rendition) = rendered(work, 50);
    assert!(
        store
            .record_photo_edit_render(work, first.revision, SealedUnder::Plain, &made)
            .await
            .expect("record")
    );
    let asset = store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    let edit = asset.edit.expect("edited");
    assert_eq!(edit.state, PhotoEditState::Ready);
    let shown = edit.rendition.expect("made");
    assert_eq!(
        (shown.media_file_id, shown.width, shown.height),
        (rendition, 3000, 2000)
    );
    assert_eq!(
        store
            .photo_original_file(work)
            .await
            .expect("original")
            .map(|m| m.id),
        Some(still.media_file.id),
        "the original stays the original"
    );
    let files = store.photo_asset_files(work).await.expect("files");
    assert_eq!(
        (files.media.len(), files.derivatives.len()),
        (2, 4),
        "the original and the edited picture, and the edit's four pictures"
    );
    assert_eq!(
        store
            .photo_derivative(
                work,
                PhotoDerivativeKind::EditedThumb,
                PhotoImageFormat::Avif
            )
            .await
            .expect("thumb")
            .map(|d| d.width),
        Some(64)
    );
    let usage = store.photo_usage(library.id).await.expect("usage");
    assert_eq!(
        (usage.stored_bytes, usage.derived_bytes),
        (before.stored_bytes, before.derived_bytes + 50 + 40),
        "an edit is made from the original, so it doesn't count"
    );

    // Saved again: pending, the last picture showing until the new one is
    // made, and a render of the old save isn't recorded over it.
    recipe.adjustments.exposure = 0.3;
    let second = store
        .save_photo_edit(work, &recipe, datetime!(2026-01-02 10:00 UTC))
        .await
        .expect("again");
    assert_eq!(second.state, PhotoEditState::Pending);
    assert!(second.revision > first.revision);
    assert_eq!(
        second.rendition.as_ref().map(|r| r.media_file_id),
        Some(rendition)
    );
    let (stale, _) = rendered(work, 60);
    assert!(
        !store
            .record_photo_edit_render(work, first.revision, SealedUnder::Plain, &stale)
            .await
            .expect("stale")
    );
    let (newer, newer_id) = rendered(work, 70);
    assert!(
        store
            .record_photo_edit_render(work, second.revision, SealedUnder::Plain, &newer)
            .await
            .expect("newer")
    );
    let files = store.photo_asset_files(work).await.expect("files");
    assert_eq!((files.media.len(), files.derivatives.len()), (2, 4));
    assert!(files.media.iter().any(|m| m.id == newer_id));
    assert!(
        files
            .derivatives
            .iter()
            .all(|d| d.path.contains(&newer_id.to_string()))
    );
    let queued = store.photo_file_removals(500).await.expect("removals");
    assert!(
        queued
            .iter()
            .filter(|p| p.contains(&rendition.to_string()))
            .count()
            == 5,
        "the old picture and its four are queued for removal"
    );

    let reverted = store
        .revert_photo_edit(work)
        .await
        .expect("revert")
        .expect("had one");
    assert_eq!(reverted.revision, second.revision);
    assert!(store.get_photo_edit(work).await.expect("gone").is_none());
    let files = store.photo_asset_files(work).await.expect("files");
    assert_eq!((files.media.len(), files.derivatives.len()), (1, 0));
    let queued = store.photo_file_removals(500).await.expect("removals");
    assert_eq!(
        queued
            .iter()
            .filter(|p| p.contains(&newer_id.to_string()))
            .count(),
        5,
        "a revert queues what the edit made"
    );
    assert!(
        store
            .get_photo_asset(work)
            .await
            .expect("asset")
            .expect("there")
            .edit
            .is_none()
    );
    assert_eq!(store.photo_usage(library.id).await.expect("usage"), before);
    assert!(
        store
            .revert_photo_edit(work)
            .await
            .expect("again")
            .is_none()
    );
    assert!(
        store
            .record_photo_edit_render(work, second.revision, SealedUnder::Plain, &newer)
            .await
            .is_ok_and(|recorded| !recorded),
        "nothing to record onto once reverted"
    );

    // A failed render keeps the edit, marked.
    let third = store
        .save_photo_edit(work, &recipe, OffsetDateTime::now_utc())
        .await
        .expect("third");
    // A render of an edit saved before the revert, finishing only now, is of
    // another edit than this one, however the two were numbered.
    assert!(third.revision > second.revision, "revisions never repeat");
    assert!(
        store
            .record_photo_edit_render(work, first.revision, SealedUnder::Plain, &stale)
            .await
            .is_ok_and(|recorded| !recorded),
        "an old render isn't this edit's"
    );
    store
        .record_photo_edit_render(
            work,
            third.revision,
            SealedUnder::Plain,
            &EditRender::Unreadable,
        )
        .await
        .expect("failed");
    assert_eq!(
        store
            .get_photo_edit(work)
            .await
            .expect("edit")
            .map(|e| e.state),
        Some(PhotoEditState::Failed)
    );

    // A locked photo's edit waits for its Locked Folder to be open, and a
    // render made before it moved isn't recorded.
    let hidden = land(
        store,
        owner.id,
        library.id,
        42,
        datetime!(2024-03-03 12:00 UTC),
        PhotoMedia::Still,
    )
    .await
    .work
    .id;
    let pending = store
        .save_photo_edit(hidden, &recipe, OffsetDateTime::now_utc())
        .await
        .expect("before locking");
    let moves = moves_of(store, hidden, FOLDER).await;
    set_up_folder(store, library.id).await;
    store
        .move_photo_asset(hidden, FOLDER, &moves)
        .await
        .expect("lock");
    let listed =
        |edits: Vec<crate::photo_edits::PhotoEdit>| edits.iter().any(|e| e.work_id == hidden);
    assert!(!listed(
        store.photo_edits_to_render(100, None).await.expect("open")
    ));
    assert!(listed(
        store
            .photo_edits_to_render(100, Some(library.id))
            .await
            .expect("locked")
    ));
    let (made, _) = rendered(hidden, 30);
    assert!(
        !store
            .record_photo_edit_render(hidden, pending.revision, SealedUnder::Plain, &made)
            .await
            .expect("made unlocked"),
        "sealed under the key it left"
    );
    assert!(
        store
            .record_photo_edit_render(hidden, pending.revision, FOLDER, &made)
            .await
            .expect("made locked")
    );

    store.delete_user(owner.id).await.expect("delete");
}

pub(super) async fn photo_timeline_between_ranges_and_memory_dismissals<S: Storage + ?Sized>(
    store: &S,
) {
    let owner = make_user("photo-memory-owner", false);
    store.upsert_user(&owner).await.expect("owner");
    let (library, photos) = make_photo_library(owner.id, "Memory Photos");
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    let at = [
        datetime!(2023-12-04 23:59:59 UTC),
        datetime!(2023-12-05 00:00 UTC),
        datetime!(2023-12-05 12:00 UTC),
        datetime!(2024-12-05 08:00 UTC),
        datetime!(2025-06-01 08:00 UTC),
    ];
    let mut landed = Vec::new();
    for (seed, taken) in (50u8..).zip(at) {
        landed.push(land(store, owner.id, library.id, seed, taken, PhotoMedia::Still).await);
    }
    let found = store
        .photo_timeline_between(
            library.id,
            &[
                (
                    datetime!(2023-12-05 00:00 UTC),
                    datetime!(2023-12-05 12:00 UTC),
                ),
                (
                    datetime!(2024-12-05 00:00 UTC),
                    datetime!(2024-12-06 00:00 UTC),
                ),
                // Overlapping ranges don't repeat what they share.
                (
                    datetime!(2024-12-04 00:00 UTC),
                    datetime!(2024-12-06 00:00 UTC),
                ),
            ],
        )
        .await
        .expect("between");
    assert_eq!(
        found.iter().map(|a| a.work_id).collect::<Vec<_>>(),
        vec![landed[1].work.id, landed[3].work.id],
        "start inclusive, end exclusive, oldest first"
    );
    assert!(
        store
            .photo_timeline_between(library.id, &[])
            .await
            .expect("none")
            .is_empty()
    );

    let now = OffsetDateTime::now_utc();
    store
        .dismiss_photo_memory(library.id, "old", now - Duration::days(90), now)
        .await
        .expect("old");
    store
        .dismiss_photo_memory(library.id, "on-this-day:2026-12-05", now, now)
        .await
        .expect("dismiss");
    store
        .dismiss_photo_memory(
            library.id,
            "on-this-day:2026-12-05",
            now,
            now - Duration::days(60),
        )
        .await
        .expect("twice");
    assert_eq!(
        store
            .dismissed_photo_memories(library.id)
            .await
            .expect("dismissed"),
        vec!["on-this-day:2026-12-05".to_string()],
        "hidden long ago is forgotten"
    );

    store.delete_user(owner.id).await.expect("delete");
}
