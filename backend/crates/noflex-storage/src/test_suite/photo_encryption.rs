// SPDX-License-Identifier: AGPL-3.0-only

//! Conformance for whether a Photos library is encrypted on disk: the
//! setting, how each upload and file is kept, converting a library a photo
//! at a time, and letting its data key go once nothing needs it.

use noflex_core::{LibraryId, UserId, WorkId};
use time::OffsetDateTime;

use super::{asset_from, make_photo_library, make_upload, make_user};
use crate::{
    error::StorageError,
    photo_encryption::{FileForm, PhotoConversion},
    photo_locked::{ResealedFile, SealedUnder},
    photos::{Derivation, NewPhotoAsset, PhotoDerivative, PhotoDerivativeKind, PhotoLibrary},
    store::Storage,
};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    a_library_says_whether_it_is_encrypted(store).await;
    uploads_say_whether_they_arrive_sealed(store).await;
    a_library_converts_a_photo_at_a_time(store).await;
    a_data_key_goes_only_once_nothing_needs_it(store).await;
}

const KEY: [u8; 32] = [9; 32];

async fn library_for<S: Storage + ?Sized>(
    store: &S,
    name: &str,
    encrypted: bool,
) -> (UserId, PhotoLibrary) {
    let owner = make_user(name, false);
    store.upsert_user(&owner).await.expect("owner");
    let (library, mut photos) = make_photo_library(owner.id, name);
    photos.encrypted = encrypted;
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    (owner.id, photos)
}

/// Land a photo whose original is at `path`.
async fn land<S: Storage + ?Sized>(
    store: &S,
    owner: UserId,
    library: LibraryId,
    seed: u8,
    path: &str,
) -> NewPhotoAsset {
    let upload = make_upload(library, seed, 100);
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let mut new = asset_from(owner, &upload, 100);
    new.media_file.path = path.to_string();
    store
        .commit_photo_upload(upload.id, &new)
        .await
        .expect("commit");
    new
}

/// Each of `work`'s files written again as `to` keeps them, at new paths.
async fn conversion_of<S: Storage + ?Sized>(
    store: &S,
    work: WorkId,
    to: SealedUnder,
) -> Vec<ResealedFile> {
    store
        .photo_asset_files(work)
        .await
        .expect("files")
        .paths()
        .map(|from| ResealedFile {
            from: from.to_string(),
            to: format!(
                "{}~{}{}",
                FileForm::strip(from),
                uuid::Uuid::now_v7().simple(),
                to.form().suffix()
            ),
        })
        .collect()
}

fn thumb(work: WorkId, path: &str) -> Derivation {
    Derivation::Made {
        thumbhash: vec![1],
        derivatives: vec![PhotoDerivative {
            work_id: work,
            kind: PhotoDerivativeKind::Thumb,
            format: crate::photo_saver::PhotoImageFormat::Jpeg,
            path: path.to_string(),
            width: 10,
            height: 10,
            size_bytes: 10,
        }],
        extracted: Vec::new(),
        size: None,
    }
}

async fn a_library_says_whether_it_is_encrypted<S: Storage + ?Sized>(store: &S) {
    let (owner, photos) = library_for(store, "plain-setting", false).await;
    let read = store.photo_library_of(owner).await.expect("read");
    assert_eq!(read.as_ref().map(|l| l.encrypted), Some(false));
    store
        .update_photo_library(&PhotoLibrary {
            encrypted: true,
            ..photos.clone()
        })
        .await
        .expect("encrypt");
    assert!(
        store
            .get_photo_library(photos.library_id)
            .await
            .expect("read")
            .expect("there")
            .encrypted
    );
}

async fn uploads_say_whether_they_arrive_sealed<S: Storage + ?Sized>(store: &S) {
    let (_, photos) = library_for(store, "plain-uploads", false).await;
    let mut plain = make_upload(photos.library_id, 1, 100);
    plain.sealed = false;
    store.begin_photo_upload(&plain, None).await.expect("begin");
    assert!(
        !store
            .get_photo_upload(plain.id)
            .await
            .expect("read")
            .expect("there")
            .sealed
    );
    // The Locked Folder seals whatever the library does.
    let mut locked = make_upload(photos.library_id, 2, 100);
    locked.sealed = false;
    locked.locked = true;
    store
        .begin_photo_upload(&locked, None)
        .await
        .expect("begin locked");
    assert!(
        store
            .get_photo_upload(locked.id)
            .await
            .expect("read")
            .expect("there")
            .sealed
    );
}

async fn a_library_converts_a_photo_at_a_time<S: Storage + ?Sized>(store: &S) {
    let (owner, photos) = library_for(store, "converting", false).await;
    let library = photos.library_id;
    let plain = land(store, owner, library, 1, "/p/a.jpg").await;
    let sealed = land(store, owner, library, 2, "/p/b.jpg.sealed").await;
    store
        .record_photo_derivation(
            plain.work.id,
            SealedUnder::Plain,
            &thumb(plain.work.id, "/p/a-thumb.jpg"),
        )
        .await
        .expect("plain pictures");

    let to_convert = store
        .photo_assets_to_convert(library, 10)
        .await
        .expect("to convert");
    assert_eq!(
        to_convert.iter().map(|a| a.work_id).collect::<Vec<_>>(),
        vec![sealed.work.id],
        "only the photo kept otherwise than the library says"
    );
    assert_eq!(
        store.photo_conversion(library).await.expect("progress"),
        PhotoConversion {
            total: 3,
            remaining: 1
        }
    );
    assert!(
        store
            .photo_libraries_to_convert()
            .await
            .expect("libraries")
            .contains(&library)
    );

    // Its files must be exactly its own, each named as it's now kept.
    let moves = conversion_of(store, sealed.work.id, SealedUnder::Plain).await;
    assert!(matches!(
        store
            .convert_photo_asset(sealed.work.id, SealedUnder::Plain, &moves[..0])
            .await,
        Err(StorageError::Conflict(_))
    ));
    let misnamed = conversion_of(store, sealed.work.id, SealedUnder::Library(KEY)).await;
    assert!(matches!(
        store
            .convert_photo_asset(sealed.work.id, SealedUnder::Plain, &misnamed)
            .await,
        Err(StorageError::InvalidInput(_))
    ));
    store
        .convert_photo_asset(sealed.work.id, SealedUnder::Plain, &moves)
        .await
        .expect("convert");
    let files = store
        .photo_asset_files(sealed.work.id)
        .await
        .expect("files");
    assert_eq!(
        files.paths().collect::<Vec<_>>(),
        vec![moves[0].to.as_str()]
    );
    let queued = store.photo_file_removals(1000).await.expect("removals");
    assert!(queued.contains(&moves[0].from), "the old file goes");
    assert_eq!(
        store.photo_conversion(library).await.expect("progress"),
        PhotoConversion {
            total: 3,
            remaining: 0
        }
    );
    assert!(
        !store
            .photo_libraries_to_convert()
            .await
            .expect("libraries")
            .contains(&library)
    );

    // Encrypting it: every file is now kept otherwise, and sealing one needs
    // the library's key as it is.
    store
        .update_photo_library(&PhotoLibrary {
            encrypted: true,
            ..photos.clone()
        })
        .await
        .expect("encrypt");
    assert_eq!(
        store
            .photo_assets_to_convert(library, 10)
            .await
            .expect("to convert")
            .len(),
        2
    );
    let moves = conversion_of(store, plain.work.id, SealedUnder::Library(KEY)).await;
    assert!(
        matches!(
            store
                .convert_photo_asset(plain.work.id, SealedUnder::Library(KEY), &moves)
                .await,
            Err(StorageError::Conflict(_))
        ),
        "no key yet"
    );
    store
        .init_photo_library_key(library, b"wrapped", &KEY)
        .await
        .expect("key");
    assert!(matches!(
        store
            .convert_photo_asset(plain.work.id, SealedUnder::Library([1; 32]), &moves)
            .await,
        Err(StorageError::Conflict(_))
    ));
    store
        .convert_photo_asset(plain.work.id, SealedUnder::Library(KEY), &moves)
        .await
        .expect("sealed");
    assert_eq!(
        store.photo_conversion(library).await.expect("progress"),
        PhotoConversion {
            total: 3,
            remaining: 1
        }
    );

    // The Locked Folder is converted by moving, never here.
    store
        .create_photo_locked_folder(library, b"folder", &[7; 32], OffsetDateTime::now_utc())
        .await
        .expect("folder");
    let into = conversion_of(store, sealed.work.id, SealedUnder::Folder([7; 32])).await;
    store
        .move_photo_asset(sealed.work.id, SealedUnder::Folder([7; 32]), &into)
        .await
        .expect("lock");
    assert_eq!(
        store.photo_conversion(library).await.expect("progress"),
        PhotoConversion {
            total: 2,
            remaining: 0
        },
        "a locked photo is sealed under its folder's key, whatever the library"
    );
    let moves = conversion_of(store, sealed.work.id, SealedUnder::Library(KEY)).await;
    assert!(matches!(
        store
            .convert_photo_asset(sealed.work.id, SealedUnder::Library(KEY), &moves)
            .await,
        Err(StorageError::Conflict(_))
    ));
    // Out of the folder into an encrypted library, under its key.
    let out = conversion_of(store, sealed.work.id, SealedUnder::Plain).await;
    assert!(matches!(
        store
            .move_photo_asset(sealed.work.id, SealedUnder::Library([1; 32]), &out)
            .await,
        Err(StorageError::InvalidInput(_) | StorageError::Conflict(_))
    ));
    let out = conversion_of(store, sealed.work.id, SealedUnder::Library(KEY)).await;
    store
        .move_photo_asset(sealed.work.id, SealedUnder::Library(KEY), &out)
        .await
        .expect("unlock");
}

async fn a_data_key_goes_only_once_nothing_needs_it<S: Storage + ?Sized>(store: &S) {
    let (owner, photos) = library_for(store, "releasing", true).await;
    let library = photos.library_id;
    store
        .init_photo_library_key(library, b"wrapped", &KEY)
        .await
        .expect("key");
    let photo = land(store, owner, library, 1, "/r/a.jpg.sealed").await;
    assert!(
        !store
            .release_photo_library_key(library)
            .await
            .expect("encrypted"),
        "an encrypted library keeps its key"
    );
    store
        .update_photo_library(&PhotoLibrary {
            encrypted: false,
            ..photos.clone()
        })
        .await
        .expect("decrypt");
    assert!(
        !store
            .release_photo_library_key(library)
            .await
            .expect("still sealed"),
        "a sealed file still needs it"
    );
    let moves = conversion_of(store, photo.work.id, SealedUnder::Plain).await;
    store
        .convert_photo_asset(photo.work.id, SealedUnder::Plain, &moves)
        .await
        .expect("plain");

    // An upload sealed as it arrives needs it until it lands or goes.
    let sealed_upload = make_upload(library, 2, 100);
    store
        .begin_photo_upload(&sealed_upload, None)
        .await
        .expect("begin");
    assert!(
        store
            .photo_libraries_to_convert()
            .await
            .expect("libraries")
            .contains(&library)
    );
    assert!(
        !store
            .release_photo_library_key(library)
            .await
            .expect("uploading")
    );
    store
        .delete_photo_upload(sealed_upload.id)
        .await
        .expect("abandon");

    assert!(
        store
            .release_photo_library_key(library)
            .await
            .expect("release")
    );
    assert_eq!(store.photo_library_key(library).await.expect("key"), None);
    assert!(
        !store
            .photo_libraries_to_convert()
            .await
            .expect("libraries")
            .contains(&library)
    );
    // Nothing is recorded as sealed under the key it let go, even once
    // there's another.
    assert!(matches!(
        store
            .record_photo_derivation(
                photo.work.id,
                SealedUnder::Library(KEY),
                &thumb(photo.work.id, "/r/a-thumb.jpg.sealed"),
            )
            .await,
        Err(StorageError::Conflict(_))
    ));
    store
        .init_photo_library_key(library, b"another", &[4; 32])
        .await
        .expect("another key");
    assert!(matches!(
        store
            .record_photo_derivation(
                photo.work.id,
                SealedUnder::Library(KEY),
                &thumb(photo.work.id, "/r/a-thumb.jpg.sealed"),
            )
            .await,
        Err(StorageError::Conflict(_))
    ));
    store
        .record_photo_derivation(
            photo.work.id,
            SealedUnder::Plain,
            &thumb(photo.work.id, "/r/a-thumb.jpg"),
        )
        .await
        .expect("plain pictures");
}
