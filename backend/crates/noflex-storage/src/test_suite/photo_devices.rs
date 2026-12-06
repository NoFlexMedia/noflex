// SPDX-License-Identifier: AGPL-3.0-only

//! Conformance for what a device asks before deleting its own copies: which
//! files the library keeps exactly as uploaded, right now.

use noflex_core::{LibraryId, MediaFileId, UserId};
use time::{Duration, OffsetDateTime};

use super::{asset_from, checksum, make_photo_library, make_upload, make_user};
use crate::{
    photo_locked::SealedUnder,
    photo_saver::{Optimization, PhotoFile, PhotoFileOrigin, PhotoHeldOriginal},
    photos::{NewPhotoAsset, PhotoFidelity, PhotoMedia},
    store::Storage,
};

async fn library_for(store: &(impl Storage + ?Sized), name: &str) -> (UserId, LibraryId) {
    let owner = make_user(name, false);
    store.upsert_user(&owner).await.expect("owner");
    let (library, photos) = make_photo_library(owner.id, name);
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    (owner.id, library.id)
}

/// A photo from `seed`, kept as `fidelity` asks, or as the library's
/// default (`OPTIMIZED`) without one.
fn photo(
    owner: UserId,
    library: LibraryId,
    seed: u8,
    fidelity: Option<PhotoFidelity>,
) -> NewPhotoAsset {
    let mut upload = make_upload(library, seed, 1000);
    upload.fidelity = fidelity;
    let mut new = asset_from(owner, &upload, 1000);
    new.asset.has_motion = false;
    new.asset.original_discard_at = Some(OffsetDateTime::now_utc() + Duration::days(30));
    new
}

async fn land(store: &(impl Storage + ?Sized), new: &NewPhotoAsset) {
    let mut upload = make_upload(new.asset.library_id, 0, new.media_file.size_bytes);
    upload.id = new.media_file.id;
    upload.file_name = new.work.title.clone();
    upload.checksum = new.asset.checksum.clone();
    upload.device_asset_id = new.asset.device_asset_id.clone();
    upload.fidelity = new.asset.fidelity_hint;
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    store
        .commit_photo_upload(upload.id, new)
        .await
        .expect("commit");
}

async fn held(
    store: &(impl Storage + ?Sized),
    library: LibraryId,
    seeds: &[u8],
) -> Vec<(String, PhotoFidelity)> {
    let asked: Vec<String> = seeds.iter().map(|&seed| checksum(seed)).collect();
    let mut held: Vec<_> = store
        .photo_originals_held(library, &asked)
        .await
        .expect("held")
        .into_iter()
        .map(
            |PhotoHeldOriginal {
                 checksum, fidelity, ..
             }| (checksum, fidelity),
        )
        .collect();
    held.sort_by(|a, b| a.0.cmp(&b.0));
    held
}

/// Only an upload the library keeps as it arrived counts: not one in the
/// trash, not one whose original was discarded for its optimized copy, and
/// not another library's.
pub(super) async fn originals_held_are_the_exact_files_kept<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = library_for(store, "photo-held-owner").await;
    let (other_owner, other) = library_for(store, "photo-held-other").await;

    let optimized = photo(owner, library, 81, None);
    let original = photo(owner, library, 82, Some(PhotoFidelity::Original));
    let mut trashed = photo(owner, library, 83, Some(PhotoFidelity::Original));
    trashed.asset.trashed_at = Some(trashed.asset.taken_at);
    let discarded = photo(owner, library, 84, None);
    let elsewhere = photo(other_owner, other, 85, Some(PhotoFidelity::Original));
    for new in [&optimized, &original, &trashed, &discarded, &elsewhere] {
        land(store, new).await;
    }

    // A Live Photo's clip joins its still: its own bytes are kept too.
    let live = |seed: u8, media: PhotoMedia| {
        let mut new = photo(owner, library, seed, Some(PhotoFidelity::Original));
        new.asset.media = media;
        new.asset.content_id = Some("LIVE-1".into());
        if media == PhotoMedia::Video {
            new.mime = "video/quicktime".into();
            new.asset.width = None;
            new.asset.height = None;
        }
        new
    };
    land(store, &live(86, PhotoMedia::Still)).await;
    land(store, &live(87, PhotoMedia::Video)).await;

    // Optimized, verified, and past its grace: the original goes.
    let work = discarded.work.id;
    let upload = store.photo_files(work).await.expect("files")[0].clone();
    let copy_id = MediaFileId::new();
    let copy = PhotoFile {
        media_file_id: copy_id,
        origin: PhotoFileOrigin::Optimized,
        source_id: Some(upload.media_file_id),
        mime: "image/avif".into(),
        size_bytes: 300,
        path: format!("/photos/derived/{copy_id}"),
        checksum: None,
        ..upload
    };
    // Only a derived original is due to go.
    store
        .record_photo_derivation(
            work,
            SealedUnder::Library,
            &crate::photos::Derivation::Made {
                thumbhash: vec![1],
                derivatives: Vec::new(),
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("derived");
    store
        .record_photo_optimization(work, SealedUnder::Library, &Optimization::Made(vec![copy]))
        .await
        .expect("record");
    store
        .mark_photo_file_verified(copy_id)
        .await
        .expect("verify");
    assert_eq!(
        held(store, library, &[84]).await,
        vec![(checksum(84), PhotoFidelity::Optimized)],
        "kept until it's discarded"
    );
    let gone = store
        .discard_photo_originals(work, OffsetDateTime::now_utc() + Duration::days(60))
        .await
        .expect("discard");
    assert_eq!(gone.len(), 1);

    assert_eq!(
        held(store, library, &[81, 82, 83, 84, 85, 86, 87, 88]).await,
        vec![
            (checksum(81), PhotoFidelity::Optimized),
            (checksum(82), PhotoFidelity::Original),
            (checksum(86), PhotoFidelity::Original),
            (checksum(87), PhotoFidelity::Original),
        ]
    );
    let optimized_held = store
        .photo_originals_held(library, &[checksum(81)])
        .await
        .expect("held");
    assert!(
        optimized_held[0].original_discard_at.is_some(),
        "an optimized one says when its original goes"
    );
    assert!(
        store
            .photo_originals_held(library, &[])
            .await
            .expect("none")
            .is_empty()
    );

    store.delete_user(owner).await.expect("delete");
    store.delete_user(other_owner).await.expect("delete other");
}
