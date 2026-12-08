// SPDX-License-Identifier: AGPL-3.0-only
//
// Conformance for the Locked Folder and imports into Photos libraries.

use noflex_core::{
    AlbumId, LibraryId, MediaFileId, PhotoFolderId, PhotoImportId, ShareLinkId, WorkId,
};
use time::OffsetDateTime;

use super::{asset_from, make_photo_library, make_upload, make_user, owner_of};
use crate::{
    error::StorageError,
    photo_edits::{EditRender, PhotoEditRecipe},
    photo_imports::{
        AttachedPhotoFolder, ImportedPhotoDetails, PhotoImport, PhotoImportArchive,
        PhotoImportSource, PhotoImportState,
    },
    photo_locked::{ResealedFile, SealedUnder},
    photo_saver::{Optimization, PhotoFile, PhotoFileOrigin, PhotoImageFormat},
    photo_sharing::{
        AlbumActivityKind, AlbumMember, AlbumRole, PartnerShare, PhotoAlbum, PhotoChange,
        PhotoScope, ShareLink,
    },
    photos::{
        Derivation, NewPhotoAsset, PhotoDerivative, PhotoDerivativeKind, PhotoLocation, UploadStart,
    },
    query::{ListWorksQuery, SearchFilters},
    store::Storage,
};

async fn land<S: Storage + ?Sized>(store: &S, library: LibraryId, seed: u8) -> NewPhotoAsset {
    let upload = make_upload(library, seed, 100);
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let new = asset_from(owner_of(store, library).await, &upload, 100);
    store
        .commit_photo_upload(upload.id, &new)
        .await
        .expect("commit");
    new
}

/// The Locked Folder key the suite's folders are set up with.
pub(super) const FOLDER: SealedUnder = SealedUnder::Folder([7; 32]);

/// Set up `library`'s Locked Folder under [`FOLDER`], unless it is.
pub(super) async fn set_up_folder<S: Storage + ?Sized>(store: &S, library: LibraryId) {
    match store
        .create_photo_locked_folder(library, b"wrapped", &[7; 32], OffsetDateTime::now_utc())
        .await
    {
        Ok(()) | Err(StorageError::Conflict(_)) => {}
        Err(error) => panic!("set up: {error}"),
    }
}

/// Where each of `work`'s files is sealed "again" on moving, as the server
/// would: a new path for each, named as `to` keeps it.
pub(super) async fn moves_of<S: Storage + ?Sized>(
    store: &S,
    work: WorkId,
    to: SealedUnder,
) -> Vec<ResealedFile> {
    let files = store.photo_asset_files(work).await.expect("files");
    files
        .paths()
        .map(|from| ResealedFile {
            from: from.to_string(),
            to: format!(
                "{}~{}{}",
                crate::photo_encryption::FileForm::strip(from),
                uuid::Uuid::now_v7().simple(),
                to.form().suffix()
            ),
        })
        .collect()
}

/// Move `work` into its library's Locked Folder, set up under [`FOLDER`],
/// or out of it.
pub(super) async fn move_in<S: Storage + ?Sized>(
    store: &S,
    work: WorkId,
    locked: bool,
) -> Vec<ResealedFile> {
    let to = if locked {
        let library = store
            .get_photo_asset(work)
            .await
            .expect("asset")
            .expect("there")
            .library_id;
        set_up_folder(store, library).await;
        FOLDER
    } else {
        SealedUnder::Plain
    };
    let moves = moves_of(store, work, to).await;
    store
        .move_photo_asset(work, to, &moves)
        .await
        .expect("move");
    moves
}

/// Every read that lists or reaches photos leaves a locked one out. A new
/// read of photos (albums, sharing, search, people, places, memories) adds
/// its own check here.
pub(super) async fn locked_photos_are_hidden_everywhere<S: Storage + ?Sized>(store: &S) {
    let owner = make_user("locked-owner", false);
    let admin = make_user("locked-admin", true);
    let member = make_user("locked-member", false);
    let partner = make_user("locked-partner", false);
    for user in [&owner, &admin, &member, &partner] {
        store.upsert_user(user).await.expect("user");
    }
    let (library, photos) = make_photo_library(owner.id, "Locked Photos");
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    let kept = land(store, library.id, 40).await;
    let hidden = land(store, library.id, 41).await;
    store
        .record_photo_derivation(
            hidden.work.id,
            SealedUnder::Plain,
            &Derivation::Made {
                thumbhash: vec![9],
                derivatives: vec![PhotoDerivative {
                    work_id: hidden.work.id,
                    kind: PhotoDerivativeKind::Thumb,
                    format: crate::photo_saver::PhotoImageFormat::Jpeg,
                    path: format!("/photos/{}-thumb", hidden.media_file.id),
                    width: 640,
                    height: 480,
                    size_bytes: 10,
                }],
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("derived");

    // Shared every way before it's locked: an album, a partner, links, and
    // the owner's favorites.
    let now = OffsetDateTime::now_utc();
    let album = PhotoAlbum {
        id: AlbumId::new(),
        owner_id: owner.id,
        title: "Before locking".into(),
        description: None,
        cover_work_id: None,
        fidelity: None,
        created_at: now,
        updated_at: now,
        item_count: 0,
        member_count: 0,
    };
    store.create_photo_album(&album).await.expect("album");
    store
        .add_photo_album_items(album.id, owner.id, &[kept.work.id, hidden.work.id], now)
        .await
        .expect("add");
    store
        .set_photo_album_member(&AlbumMember {
            album_id: album.id,
            user_id: member.id,
            role: AlbumRole::Viewer,
            added_at: now,
        })
        .await
        .expect("member");
    store
        .set_partner_share(&PartnerShare {
            owner_id: owner.id,
            partner_id: partner.id,
            since: None,
            in_timeline: true,
            created_at: now,
            people: Vec::new(),
        })
        .await
        .expect("partner");
    store
        .set_partner_share_in_timeline(owner.id, partner.id, true)
        .await
        .expect("merge");
    let link = ShareLink {
        id: ShareLinkId::new(),
        owner_id: owner.id,
        album_id: None,
        title: None,
        created_at: now,
        expires_at: None,
        password_hash: None,
        allow_download: false,
        item_count: 0,
    };
    store
        .create_share_link(&link, &[kept.work.id, hidden.work.id])
        .await
        .expect("link");
    let album_link = ShareLink {
        id: ShareLinkId::new(),
        album_id: Some(album.id),
        ..link.clone()
    };
    store
        .create_share_link(&album_link, &[])
        .await
        .expect("album link");
    store
        .change_photo_assets(owner.id, &[hidden.work.id], &PhotoChange::Favorite(true))
        .await
        .expect("favorite");
    for user in [member.id, partner.id] {
        assert!(
            store
                .user_can_access_work(user, hidden.work.id)
                .await
                .expect("shared")
        );
    }

    // Liked and commented on in the album too.
    store
        .set_photo_album_like(
            album.id,
            Some(hidden.work.id),
            member.id,
            true,
            now + time::Duration::seconds(1),
        )
        .await
        .expect("like");
    store
        .add_photo_album_comment(&super::photo_social::comment(
            album.id,
            Some(hidden.work.id),
            member.id,
            "Before",
            now + time::Duration::seconds(1),
        ))
        .await
        .expect("comment");
    let (owner_id, member_id, album_id, hidden_id, album_link_id) =
        (owner.id, member.id, album.id, hidden.work.id, album_link.id);
    let social = || async move {
        let mut seen = 0;
        for viewer in [owner_id, member_id] {
            seen += store
                .photo_album_comments(album_id, Some(hidden_id), viewer, 100)
                .await
                .expect("comments")
                .len();
            seen += store
                .photo_album_likes(album_id, Some(hidden_id), viewer)
                .await
                .expect("likes")
                .len();
        }
        let feed = store
            .photo_album_activity(album_id, 100)
            .await
            .expect("activity");
        seen += feed
            .iter()
            .filter(|a| a.comment.is_some() || a.kind == AlbumActivityKind::Liked)
            .count();
        let unread = store
            .photo_album_unread(album_id, owner_id)
            .await
            .expect("unread")
            .expect("theirs");
        // The member joined as the album was made, so it's the like and comment.
        seen += unread.count as usize;
        seen
    };
    assert_eq!(social().await, 8);
    store
        .set_share_link_comments(album_link.id, true)
        .await
        .expect("link shows comments");
    let link_comments = || async move {
        store
            .share_link_comments(album_link_id, 100)
            .await
            .expect("link comments")
            .len()
    };
    assert_eq!(link_comments().await, 1);
    // What the models found in both, and a person in both.
    let analysed = super::photo_intelligence::analyse_alike(
        store,
        library.id,
        &[kept.work.id, hidden.work.id],
    )
    .await;

    let moves = move_in(store, hidden.work.id, true).await;
    assert_eq!(moves.len(), 2, "the original and its thumbnail");
    super::photo_intelligence::locked_is_left_out(
        store,
        library.id,
        &analysed,
        kept.work.id,
        hidden.work.id,
    )
    .await;
    let files = store
        .photo_asset_files(hidden.work.id)
        .await
        .expect("files");
    assert!(
        files
            .paths()
            .all(|path| moves.iter().any(|file| file.to == path))
    );
    let queued = store.photo_file_removals(100).await.expect("removals");
    for file in &moves {
        assert!(queued.contains(&file.from), "the old copy goes");
    }
    store
        .forget_photo_file_removals(&queued)
        .await
        .expect("forget");
    assert!(matches!(
        store.move_photo_asset(hidden.work.id, FOLDER, &moves).await,
        Err(StorageError::Conflict(_))
    ));

    let months = store
        .photo_months(owner.id, PhotoScope::Timeline)
        .await
        .expect("months");
    assert_eq!(months.iter().map(|m| m.count).sum::<u32>(), 1);
    let month = &kept.asset.taken_month;
    let listed = store
        .photo_month_assets(owner.id, PhotoScope::Timeline, month)
        .await
        .expect("month");
    assert_eq!(
        listed.iter().map(|a| a.work_id).collect::<Vec<_>>(),
        vec![kept.work.id]
    );
    // Memories are picked from the timeline by date.
    let day = time::Duration::days(1);
    let around = |asset: &crate::photos::PhotoAsset| (asset.taken_at - day, asset.taken_at + day);
    assert_eq!(
        store
            .photo_timeline_between(library.id, &[around(&kept.asset), around(&hidden.asset)])
            .await
            .expect("by date")
            .iter()
            .map(|a| a.work_id)
            .collect::<Vec<_>>(),
        vec![kept.work.id]
    );
    assert_eq!(
        store
            .photo_checksums_present(
                library.id,
                &[kept.asset.checksum.clone(), hidden.asset.checksum.clone()],
                false,
                false,
            )
            .await
            .expect("checksums"),
        vec![kept.asset.checksum.clone()]
    );
    assert_eq!(
        store
            .photo_checksums_present(
                library.id,
                &[kept.asset.checksum.clone(), hidden.asset.checksum.clone()],
                true,
                false,
            )
            .await
            .expect("checksums"),
        vec![hidden.asset.checksum.clone()],
        "asked for the Locked Folder, one out in the library is begun, to move in"
    );
    assert!(
        store
            .photo_assets_to_derive(500)
            .await
            .expect("to derive")
            .iter()
            .all(|a| a.work_id != hidden.work.id)
    );
    // Its copies wait for its folder to be open: their key is out of reach.
    store
        .set_photo_fidelity(
            library.id,
            &[hidden.work.id],
            Some(crate::photos::PhotoFidelity::Optimized),
            OffsetDateTime::now_utc(),
        )
        .await
        .expect("optimize it");
    let optimizing = |open: Vec<LibraryId>| async move {
        store
            .photo_assets_to_optimize(500, &open)
            .await
            .expect("to optimize")
            .iter()
            .any(|a| a.work_id == hidden.work.id)
    };
    assert!(!optimizing(Vec::new()).await);
    assert!(optimizing(vec![library.id]).await);
    for user in [owner.id, admin.id] {
        assert!(
            !store
                .user_can_access_work(user, hidden.work.id)
                .await
                .expect("access")
        );
        assert!(
            store
                .accessible_work_ids(user, &[hidden.work.id, kept.work.id])
                .await
                .expect("accessible")
                .iter()
                .all(|w| *w != hidden.work.id)
        );
        for library in [Some(library.id), None] {
            let works = store
                .list_works(&ListWorksQuery {
                    access_user_id: Some(user),
                    library,
                    limit: 200,
                    ..Default::default()
                })
                .await
                .expect("list")
                .items;
            assert!(works.iter().all(|w| w.id != hidden.work.id));
        }
        assert!(
            store
                .search_lexical(
                    &hidden.work.title,
                    &SearchFilters::default(),
                    Some(user),
                    20
                )
                .await
                .expect("search")
                .iter()
                .all(|hit| hit.work != hidden.work.id)
        );
    }
    // Nor through anything it was shared by.
    let ids = |assets: Vec<crate::photos::PhotoAsset>| -> Vec<WorkId> {
        assets.into_iter().map(|a| a.work_id).collect()
    };
    for (viewer, scope) in [
        (member.id, PhotoScope::Album(album.id)),
        (owner.id, PhotoScope::Album(album.id)),
        (partner.id, PhotoScope::Partner(owner.id)),
        (partner.id, PhotoScope::Timeline),
        (owner.id, PhotoScope::Favorites),
    ] {
        assert!(
            !ids(store
                .photo_month_assets(viewer, scope, month)
                .await
                .expect("scope"))
            .contains(&hidden.work.id),
            "{scope:?} leaves the locked photo out"
        );
    }
    assert_eq!(
        ids(store
            .photo_month_assets(member.id, PhotoScope::Album(album.id), month)
            .await
            .expect("album")),
        vec![kept.work.id]
    );
    for user in [member.id, partner.id] {
        assert!(
            !store
                .user_can_access_work(user, hidden.work.id)
                .await
                .expect("locked from them")
        );
    }
    assert_eq!(
        store
            .get_photo_album(album.id)
            .await
            .expect("album")
            .expect("there")
            .item_count,
        1
    );
    assert_ne!(
        store
            .photo_album_cover(album.id, member.id)
            .await
            .expect("cover")
            .map(|c| c.work_id),
        Some(hidden.work.id)
    );
    for shared in [link.id, album_link.id] {
        assert_eq!(
            ids(store.share_link_assets(shared).await.expect("link")),
            vec![kept.work.id],
            "a link doesn't show it"
        );
        assert!(
            store
                .share_link_asset(shared, hidden.work.id)
                .await
                .expect("link asset")
                .is_none()
        );
    }

    assert_eq!(social().await, 0, "its likes and comments are hidden");
    assert_eq!(link_comments().await, 0, "nor through a link");
    assert!(matches!(
        store
            .add_photo_album_comment(&super::photo_social::comment(
                album.id,
                Some(hidden.work.id),
                owner.id,
                "Locked",
                now,
            ))
            .await,
        Err(StorageError::NotFound)
    ));

    let in_folder = store.locked_photo_assets(library.id).await.expect("locked");
    assert_eq!(in_folder.len(), 1);
    assert_eq!(in_folder[0].work_id, hidden.work.id);
    assert!(in_folder[0].locked);

    move_in(store, hidden.work.id, false).await;
    assert_eq!(social().await, 8, "out again, they come back");
    for user in [owner.id, member.id, partner.id] {
        assert!(
            store
                .user_can_access_work(user, hidden.work.id)
                .await
                .expect("access"),
            "out of the Locked Folder, it's shared as before"
        );
    }
    assert!(
        !store
            .user_can_access_work(admin.id, hidden.work.id)
            .await
            .expect("admin access")
    );
    assert!(
        store
            .locked_photo_assets(library.id)
            .await
            .expect("locked")
            .is_empty()
    );
    for user in [&owner, &admin, &member, &partner] {
        store.delete_user(user.id).await.expect("delete");
    }
}

/// Organizing an owner's photos never reaches into their Locked Folder:
/// what's in it changes, or goes, only from inside it.
pub(super) async fn owner_changes_leave_locked_photos_alone<S: Storage + ?Sized>(store: &S) {
    let owner = make_user("locked-organizer", false);
    store.upsert_user(&owner).await.expect("user");
    let (library, photos) = make_photo_library(owner.id, "Organized Photos");
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    let now = OffsetDateTime::now_utc();
    let locked = land(store, library.id, 50).await.work.id;
    let trashed = land(store, library.id, 51).await.work.id;
    store
        .change_photo_assets(owner.id, &[trashed], &PhotoChange::Trash(now))
        .await
        .expect("trash");
    for work in [locked, trashed] {
        move_in(store, work, true).await;
    }
    let before = store
        .get_photo_asset(locked)
        .await
        .expect("asset")
        .expect("there");
    for change in [
        PhotoChange::Favorite(true),
        PhotoChange::Archived(true),
        PhotoChange::Trash(now),
        PhotoChange::Edit {
            taken: Some(crate::photo_sharing::TakenEdit::Shift(
                time::Duration::days(3),
            )),
            location: Some(Some(PhotoLocation {
                latitude: 1.0,
                longitude: 2.0,
                altitude: None,
            })),
        },
    ] {
        assert!(
            store
                .change_photo_assets(owner.id, &[locked], &change)
                .await
                .expect("change")
                .is_empty(),
            "{change:?} finds nothing to change"
        );
    }
    assert_eq!(
        store.get_photo_asset(locked).await.expect("asset"),
        Some(before)
    );
    assert!(
        store
            .change_photo_assets(owner.id, &[trashed], &PhotoChange::Restore)
            .await
            .expect("restore")
            .is_empty()
    );
    let album = PhotoAlbum {
        id: AlbumId::new(),
        owner_id: owner.id,
        title: "Not the locked one".into(),
        description: None,
        cover_work_id: None,
        fidelity: None,
        created_at: now,
        updated_at: now,
        item_count: 0,
        member_count: 0,
    };
    store.create_photo_album(&album).await.expect("album");
    assert!(
        store
            .add_photo_album_items(album.id, owner.id, &[locked], now)
            .await
            .expect("add")
            .is_empty()
    );
    for works in [None, Some(vec![trashed])] {
        assert!(
            store
                .purge_trashed_photos(&crate::photo_sharing::TrashPurge::Owner {
                    owner: owner.id,
                    works,
                })
                .await
                .expect("purge")
                .is_empty()
        );
    }
    let trashed_still = store
        .get_photo_asset(trashed)
        .await
        .expect("asset")
        .expect("still there");
    assert!(trashed_still.locked && trashed_still.trashed_at.is_some());
    store.delete_user(owner.id).await.expect("delete");
}

/// An upload outside the Locked Folder can't find what's in it, and one
/// bound for the folder finds what's out in the library, to move it in.
pub(super) async fn uploads_dont_reach_into_the_locked_folder<S: Storage + ?Sized>(store: &S) {
    let owner = make_user("locked-uploader", false);
    store.upsert_user(&owner).await.expect("user");
    let (library, photos) = make_photo_library(owner.id, "Uploaded Photos");
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    let out = land(store, library.id, 60).await;
    let inside = land(store, library.id, 61).await;
    move_in(store, inside.work.id, true).await;

    // Sent to the library, the locked photo's bytes are a new photo, as
    // though the folder weren't there.
    let again = make_upload(library.id, 61, 100);
    let UploadStart::New(again) = store.begin_photo_upload(&again, None).await.expect("begin")
    else {
        panic!("a locked photo is found from outside the folder");
    };
    let twin = asset_from(owner.id, &again, 100);
    store
        .commit_photo_upload(again.id, &twin)
        .await
        .expect("lands beside the locked one");
    // Moving either copy across would leave two of it on one side.
    let moves = moves_of(store, twin.work.id, FOLDER).await;
    assert!(matches!(
        store.move_photo_asset(twin.work.id, FOLDER, &moves).await,
        Err(StorageError::Conflict(_))
    ));

    // An upload in flight on one side isn't resumed from the other.
    let pending = make_upload(library.id, 62, 100);
    assert!(matches!(
        store
            .begin_photo_upload(&pending, None)
            .await
            .expect("begin"),
        UploadStart::New(_)
    ));
    let mut bound = make_upload(library.id, 62, 100);
    bound.locked = true;
    assert!(matches!(
        store.begin_photo_upload(&bound, None).await.expect("begin"),
        UploadStart::New(_)
    ));

    // Bound for the folder, a photo finds itself there, then out in the
    // library.
    for (seed, found) in [(61, inside.work.id), (60, out.work.id)] {
        let mut bound = make_upload(library.id, seed, 100);
        bound.locked = true;
        assert_eq!(
            store.begin_photo_upload(&bound, None).await.expect("begin"),
            UploadStart::Existing(found)
        );
    }
    store.delete_user(owner.id).await.expect("delete");
}

pub(super) async fn locked_folder_keys_and_reset<S: Storage + ?Sized>(store: &S) {
    let owner = make_user("locked-reset-owner", false);
    store.upsert_user(&owner).await.expect("user");
    let (library, photos) = make_photo_library(owner.id, "Reset Photos");
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    let now = OffsetDateTime::now_utc();
    assert_eq!(store.photo_locked_key(library.id).await.expect("key"), None);
    assert!(matches!(
        store.replace_photo_locked_key(library.id, b"k", now).await,
        Err(StorageError::NotFound)
    ));
    assert!(matches!(
        store
            .create_photo_locked_folder(LibraryId::new(), b"k", &[7; 32], now)
            .await,
        Err(StorageError::NotFound)
    ));
    store
        .create_photo_locked_folder(library.id, b"first", &[7; 32], now)
        .await
        .expect("set up");
    assert!(
        store.photos_key_in_use().await.expect("in use"),
        "a Locked Folder's passphrase is peppered with the server's key"
    );
    assert!(matches!(
        store
            .create_photo_locked_folder(library.id, b"again", &[7; 32], now)
            .await,
        Err(StorageError::Conflict(_))
    ));
    store
        .replace_photo_locked_key(library.id, b"second", now)
        .await
        .expect("change");
    assert_eq!(
        store.photo_locked_key(library.id).await.expect("key"),
        Some(b"second".to_vec())
    );

    let kept = land(store, library.id, 50).await;
    let locked = land(store, library.id, 51).await;
    let moves = move_in(store, locked.work.id, true).await;
    let mut bound = make_upload(library.id, 52, 100);
    bound.locked = true;
    store
        .begin_photo_upload(&bound, None)
        .await
        .expect("locked upload");
    assert!(
        store
            .get_photo_upload(bound.id)
            .await
            .expect("upload")
            .expect("kept")
            .locked
    );

    assert_eq!(
        store
            .reset_photo_locked_folder(library.id)
            .await
            .expect("reset"),
        1
    );
    assert_eq!(store.photo_locked_key(library.id).await.expect("key"), None);
    assert_eq!(
        store.get_photo_asset(locked.work.id).await.expect("gone"),
        None
    );
    assert!(
        store
            .get_photo_asset(kept.work.id)
            .await
            .expect("kept")
            .is_some()
    );
    assert_eq!(
        store.get_photo_upload(bound.id).await.expect("upload"),
        None,
        "an upload bound for the folder can't land under a key that's gone"
    );
    let queued = store.photo_file_removals(100).await.expect("removals");
    for file in &moves {
        assert!(queued.contains(&file.to));
    }
    store
        .forget_photo_file_removals(&queued)
        .await
        .expect("forget");
    store.delete_user(owner.id).await.expect("delete");
}

/// What a worker sealed is recorded only while its asset's files are still
/// under that key: not once the asset moved across, and not under a Locked
/// Folder key a reset retired, even with the asset back in a new folder by
/// then. Each step is the losing side of a race, called in its losing order.
pub(super) async fn nothing_is_recorded_under_a_key_the_asset_left<S: Storage + ?Sized>(store: &S) {
    let owner = make_user("sealed-owner", false);
    store.upsert_user(&owner).await.expect("user");
    let (library, photos) = make_photo_library(owner.id, "Sealed Photos");
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    let work = land(store, library.id, 70).await.work.id;
    let thumb = |path: &str| PhotoDerivative {
        work_id: work,
        kind: PhotoDerivativeKind::Thumb,
        format: PhotoImageFormat::Jpeg,
        path: path.into(),
        width: 64,
        height: 48,
        size_bytes: 10,
    };
    let made = |path: &str| Derivation::Made {
        thumbhash: vec![1],
        derivatives: vec![thumb(path)],
        extracted: Vec::new(),
        size: None,
    };
    let edit = store
        .save_photo_edit(work, &PhotoEditRecipe::default(), OffsetDateTime::now_utc())
        .await
        .expect("edit");
    let refused = |sealed: SealedUnder| async move {
        assert!(matches!(
            store
                .record_photo_derivation(work, sealed, &made("/sealed/derived"))
                .await,
            Err(StorageError::Conflict(_))
        ));
        assert!(matches!(
            store
                .record_photo_derivative(&thumb("/sealed/on-demand"), sealed)
                .await,
            Err(StorageError::Conflict(_))
        ));
        assert!(matches!(
            store
                .record_photo_optimization(work, sealed, &Optimization::Failed)
                .await,
            Err(StorageError::Conflict(_))
        ));
        assert!(
            !store
                .record_photo_edit_render(work, edit.revision, sealed, &EditRender::Unreadable)
                .await
                .expect("render")
        );
        assert!(
            store
                .photo_derivative(work, PhotoDerivativeKind::Thumb, PhotoImageFormat::Jpeg)
                .await
                .expect("derivative")
                .is_none()
        );
    };

    // Made under the library's key, then moved into the folder.
    move_in(store, work, true).await;
    refused(SealedUnder::Plain).await;

    // Made under the folder's key; meanwhile moved out, the folder reset and
    // set up again under another key, and moved back in.
    move_in(store, work, false).await;
    assert_eq!(
        store
            .reset_photo_locked_folder(library.id)
            .await
            .expect("reset"),
        0
    );
    let moves = moves_of(store, work, FOLDER).await;
    assert!(
        matches!(
            store.move_photo_asset(work, FOLDER, &moves).await,
            Err(StorageError::Conflict(_))
        ),
        "no folder to move into"
    );
    let newer = SealedUnder::Folder([8; 32]);
    store
        .create_photo_locked_folder(library.id, b"newer", &[8; 32], OffsetDateTime::now_utc())
        .await
        .expect("set up again");
    assert!(
        matches!(
            store.move_photo_asset(work, FOLDER, &moves).await,
            Err(StorageError::Conflict(_))
        ),
        "sealed under the key the reset retired"
    );
    assert!(
        !store
            .get_photo_asset(work)
            .await
            .expect("asset")
            .expect("there")
            .locked
    );
    store
        .move_photo_asset(work, newer, &moves)
        .await
        .expect("under the folder's key now");
    refused(FOLDER).await;

    // Under the key its files are under, it's kept, and a picture replaced
    // is queued to go.
    store
        .record_photo_derivation(work, newer, &made("/sealed/first"))
        .await
        .expect("derived");
    store
        .record_photo_derivative(&thumb("/sealed/second"), newer)
        .await
        .expect("remade");
    assert!(
        store
            .photo_file_removals(500)
            .await
            .expect("removals")
            .contains(&"/sealed/first".to_string())
    );
    let queued = store.photo_file_removals(500).await.expect("removals");
    store
        .forget_photo_file_removals(&queued)
        .await
        .expect("forget");
    store.delete_user(owner.id).await.expect("delete");
}

/// An original sent again is matched by its bytes alone, and lands only on
/// the side of the Locked Folder its upload was sealed for: moved across
/// since the upload began, it's refused.
pub(super) async fn a_restore_lands_only_on_the_side_it_was_sealed_for<S: Storage + ?Sized>(
    store: &S,
) {
    let owner = make_user("restore-side-owner", false);
    store.upsert_user(&owner).await.expect("user");
    let (library, photos) = make_photo_library(owner.id, "Restored Photos");
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");
    let mut upload = make_upload(library.id, 80, 100);
    upload.fidelity = None;
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let mut new = asset_from(owner.id, &upload, 100);
    new.asset.has_motion = false;
    new.asset.original_discard_at = Some(OffsetDateTime::now_utc());
    let work = new.work.id;
    store
        .commit_photo_upload(upload.id, &new)
        .await
        .expect("commit");
    // Only a derived original is due to go.
    store
        .record_photo_derivation(
            work,
            SealedUnder::Plain,
            &Derivation::Made {
                thumbhash: vec![1],
                derivatives: Vec::new(),
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("derived");
    let original = store.photo_files(work).await.expect("files")[0].clone();
    let copy = PhotoFile {
        media_file_id: MediaFileId::new(),
        origin: PhotoFileOrigin::Optimized,
        source_id: Some(original.media_file_id),
        path: format!("/sealed/copy-{work}"),
        checksum: None,
        verified: true,
        ..original.clone()
    };
    store
        .record_photo_optimization(
            work,
            SealedUnder::Plain,
            &Optimization::Made(vec![copy.clone()]),
        )
        .await
        .expect("optimized");
    store
        .mark_photo_file_verified(copy.media_file_id)
        .await
        .expect("verified");
    let later = OffsetDateTime::now_utc() + time::Duration::days(1);
    assert_eq!(
        store
            .discard_photo_originals(work, later)
            .await
            .expect("discard")
            .len(),
        1
    );
    // Another photo a phone gave the same id restores nothing: its bytes
    // aren't the asset's.
    let mut stranger = make_upload(library.id, 81, 100);
    stranger.device_asset_id = Some("device-80".into());
    let UploadStart::New(stranger) = store
        .begin_photo_upload(&stranger, None)
        .await
        .expect("begin")
    else {
        panic!("another photo is new");
    };
    assert_eq!(stranger.restores, None);
    let mut again = make_upload(library.id, 80, 100);
    again.device_asset_id = None;
    let UploadStart::New(started) = store.begin_photo_upload(&again, None).await.expect("begin")
    else {
        panic!("its original comes back");
    };
    assert_eq!(started.restores, Some(work));
    let restored = PhotoFile {
        media_file_id: started.id,
        path: format!("/sealed/{}", started.id),
        ..original
    };

    move_in(store, work, true).await;
    assert!(matches!(
        store.restore_photo_original(started.id, &restored).await,
        Err(StorageError::Conflict(_))
    ));
    assert!(
        !store
            .get_photo_asset(work)
            .await
            .expect("asset")
            .expect("there")
            .has_original
    );
    move_in(store, work, false).await;
    assert_eq!(
        store
            .restore_photo_original(started.id, &restored)
            .await
            .expect("back on its side"),
        work
    );
    store.delete_user(owner.id).await.expect("delete");
}

fn import(library: LibraryId, source: PhotoImportSource) -> PhotoImport {
    PhotoImport {
        id: PhotoImportId::new(),
        library_id: library,
        source,
        folder_id: None,
        state: PhotoImportState::Receiving,
        total: None,
        imported: 0,
        skipped: 0,
        failed: 0,
        error: None,
        created_at: OffsetDateTime::now_utc()
            .replace_nanosecond(0)
            .expect("whole second"),
        finished_at: None,
    }
}

pub(super) async fn photo_imports_round_trip<S: Storage + ?Sized>(store: &S) {
    let owner = make_user("import-owner", false);
    store.upsert_user(&owner).await.expect("user");
    let (library, photos) = make_photo_library(owner.id, "Imported Photos");
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("create");

    let folder = AttachedPhotoFolder {
        id: PhotoFolderId::new(),
        library_id: library.id,
        path: "/srv/photos/old".into(),
        attached_at: OffsetDateTime::now_utc()
            .replace_nanosecond(0)
            .expect("whole second"),
    };
    store.attach_photo_folder(&folder).await.expect("attach");
    assert!(matches!(
        store
            .attach_photo_folder(&AttachedPhotoFolder {
                id: PhotoFolderId::new(),
                ..folder.clone()
            })
            .await,
        Err(StorageError::Conflict(_))
    ));
    assert!(matches!(
        store
            .attach_photo_folder(&AttachedPhotoFolder {
                id: PhotoFolderId::new(),
                library_id: LibraryId::new(),
                ..folder.clone()
            })
            .await,
        Err(StorageError::NotFound)
    ));
    assert_eq!(
        store
            .attached_photo_folders(Some(library.id))
            .await
            .expect("folders"),
        vec![folder.clone()]
    );

    let takeout = import(library.id, PhotoImportSource::Takeout);
    let archives: Vec<PhotoImportArchive> = (0..2)
        .map(|position| PhotoImportArchive {
            import_id: takeout.id,
            position,
            file_name: format!("takeout-00{position}.zip"),
            size_bytes: 1_000,
            path: format!("/photos/.imports/{}-{position}", takeout.id),
        })
        .collect();
    let before = store.photo_usage(library.id).await.expect("usage");
    assert!(matches!(
        store
            .create_photo_import(&takeout, &archives, Some(before.total() + 1_999))
            .await,
        Err(StorageError::InvalidInput(_))
    ));
    store
        .create_photo_import(&takeout, &archives, Some(before.total() + 2_000))
        .await
        .expect("create import");
    assert_eq!(
        store
            .photo_usage(library.id)
            .await
            .expect("usage")
            .reserved_bytes,
        before.reserved_bytes + 2_000,
        "archives on their way count against the quota"
    );
    let second = import(library.id, PhotoImportSource::Takeout);
    assert!(matches!(
        store.create_photo_import(&second, &[], None).await,
        Err(StorageError::Conflict(_))
    ));
    let created = takeout.created_at;
    assert!(
        store
            .stale_photo_imports(created)
            .await
            .expect("stale")
            .is_empty()
    );
    assert_eq!(
        store
            .stale_photo_imports(created + time::Duration::seconds(1))
            .await
            .expect("stale"),
        vec![takeout.clone()]
    );
    assert_eq!(
        store
            .photo_import_archives(takeout.id)
            .await
            .expect("archives"),
        archives
    );
    let mut from_folder = import(library.id, PhotoImportSource::Folder);
    from_folder.folder_id = Some(folder.id);
    from_folder.state = PhotoImportState::Queued;
    from_folder.created_at += time::Duration::seconds(1);
    store
        .create_photo_import(&from_folder, &[], None)
        .await
        .expect("folder import");
    assert_eq!(
        store.next_queued_photo_import().await.expect("next"),
        Some(from_folder.clone()),
        "one still receiving isn't queued"
    );
    let mut running = from_folder.clone();
    running.state = PhotoImportState::Running;
    running.total = Some(10);
    running.imported = 3;
    assert_eq!(
        store.update_photo_import(&running).await.expect("update"),
        PhotoImportState::Running
    );
    assert_eq!(store.next_queued_photo_import().await.expect("next"), None);
    assert_eq!(
        store
            .requeue_running_photo_imports()
            .await
            .expect("requeue"),
        1
    );
    let mut cancelled = running.clone();
    cancelled.state = PhotoImportState::Cancelled;
    store.update_photo_import(&cancelled).await.expect("cancel");
    running.imported = 4;
    assert_eq!(
        store.update_photo_import(&running).await.expect("late"),
        PhotoImportState::Cancelled,
        "a cancel isn't undone by the worker's last report"
    );
    let stored = store
        .get_photo_import(running.id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!(
        (stored.state, stored.imported),
        (PhotoImportState::Cancelled, 4)
    );

    // The last two archives arriving together each queue the import; the
    // later doesn't queue it again once it's running or done.
    let mut queued = takeout.clone();
    queued.state = PhotoImportState::Queued;
    assert_eq!(
        store.update_photo_import(&queued).await.expect("queue"),
        PhotoImportState::Queued
    );
    let mut done = queued.clone();
    done.state = PhotoImportState::Running;
    store.update_photo_import(&done).await.expect("run");
    assert_eq!(
        store.update_photo_import(&queued).await.expect("again"),
        PhotoImportState::Running
    );
    done.state = PhotoImportState::Done;
    done.imported = 7;
    store.update_photo_import(&done).await.expect("finish");
    assert_eq!(
        store.update_photo_import(&queued).await.expect("late"),
        PhotoImportState::Done
    );
    let stored = store
        .get_photo_import(takeout.id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!((stored.state, stored.imported), (PhotoImportState::Done, 7));
    assert_eq!(
        store
            .photo_imports(library.id, 10)
            .await
            .expect("list")
            .iter()
            .map(|i| i.id)
            .collect::<Vec<_>>(),
        vec![from_folder.id, takeout.id],
        "newest first"
    );

    let landed = land(store, library.id, 60).await;
    let elsewhere = PhotoLocation {
        latitude: 1.5,
        longitude: 2.5,
        altitude: None,
    };
    let details = ImportedPhotoDetails {
        location: Some(elsewhere),
        description: Some("Lighthouse at dusk".into()),
        favorite: true,
        archived: false,
        albums: vec!["Trip".into(), "Best of".into()],
    };
    store
        .record_imported_photo_details(landed.work.id, &details)
        .await
        .expect("details");
    store
        .record_imported_photo_details(
            landed.work.id,
            &ImportedPhotoDetails {
                description: Some("later".into()),
                archived: true,
                albums: vec!["Trip".into()],
                ..Default::default()
            },
        )
        .await
        .expect("again");
    let asset = store
        .get_photo_asset(landed.work.id)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.favorite);
    assert!(asset.archived, "Takeout's archive is kept");
    assert_eq!(
        asset.location, landed.asset.location,
        "the photo's own place wins"
    );
    assert_eq!(
        store
            .get_work(landed.work.id)
            .await
            .expect("work")
            .expect("there")
            .overview
            .as_deref(),
        Some("Lighthouse at dusk")
    );
    let mut albums = store.photo_albums_for(owner.id).await.expect("albums");
    albums.sort_by(|a, b| a.title.cmp(&b.title));
    assert_eq!(
        albums
            .iter()
            .map(|album| (album.title.as_str(), album.item_count))
            .collect::<Vec<_>>(),
        vec![("Best of", 1), ("Trip", 1)],
        "each name is one album of the owner's, made once"
    );
    let upload = make_upload(library.id, 61, 100);
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let mut placeless = asset_from(owner_of(store, library.id).await, &upload, 100);
    placeless.asset.location = None;
    store
        .commit_photo_upload(upload.id, &placeless)
        .await
        .expect("commit");
    store
        .record_imported_photo_details(
            placeless.work.id,
            &ImportedPhotoDetails {
                location: Some(elsewhere),
                ..Default::default()
            },
        )
        .await
        .expect("place");
    assert_eq!(
        store
            .get_photo_asset(placeless.work.id)
            .await
            .expect("asset")
            .expect("there")
            .location,
        Some(elsewhere),
        "a photo without a place takes Takeout's"
    );

    assert_eq!(
        store
            .photo_download_file(landed.work.id)
            .await
            .expect("download")
            .map(|m| m.id),
        Some(landed.media_file.id)
    );
    assert_eq!(
        store.detach_photo_folder(folder.id).await.expect("detach"),
        Some(folder.clone())
    );
    assert_eq!(
        store
            .get_photo_import(from_folder.id)
            .await
            .expect("import")
            .expect("stays")
            .folder_id,
        None,
        "an import outlives the folder it read"
    );

    let purge = store
        .delete_account(owner.id, OffsetDateTime::now_utc())
        .await
        .expect("delete")
        .expect("purge");
    for archive in &archives {
        assert!(purge.files.contains(&archive.path), "archives go too");
    }
    assert!(purge.files.contains(&landed.media_file.path));
    assert_eq!(
        store.get_photo_import(takeout.id).await.expect("gone"),
        None
    );
    assert!(
        store
            .attached_photo_folders(None)
            .await
            .expect("folders")
            .is_empty()
    );
    store
        .finish_account_purge(owner.id)
        .await
        .expect("finish purge");
}
