// SPDX-License-Identifier: AGPL-3.0-only
//
// Conformance checks for organizing and sharing photos: the views of a
// library, the trash, albums and their members, partner sharing and public
// links. Every grant of access is checked from each side: who should see a
// photo, and who mustn't.

use noflex_core::{AlbumId, LibraryId, ShareLinkId, UserId, WorkId};
use time::{Duration, OffsetDateTime, macros::datetime};

use super::{asset_from, make_photo_library, make_upload, make_user};
use crate::{
    photo_sharing::{
        AlbumAccess, AlbumActivityKind, AlbumMember, AlbumRole, PartnerShare, PhotoAlbum,
        PhotoChange, PhotoScope, ShareLink, TakenEdit, TrashPurge,
    },
    photos::{PhotoAsset, PhotoLocation, PhotoMonth},
    store::Storage,
};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    photo_views_trash_and_edits(store).await;
    album_members_see_its_items_and_nothing_else(store).await;
    partner_sees_the_library_from_the_shared_date(store).await;
    share_links_show_only_their_photos(store).await;
    grants_are_checked_as_they_are_written(store).await;
    purging_a_burst_cover_brings_out_its_frames(store).await;
    a_burst_goes_to_the_trash_and_back_whole(store).await;
    a_burst_stays_whole_on_each_side_of_the_locked_folder(store).await;
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .expect("whole second")
}

/// A user with a Photos library of their own.
async fn photographer<S: Storage + ?Sized>(
    store: &S,
    name: &str,
    is_admin: bool,
) -> (UserId, LibraryId) {
    let user = make_user(name, is_admin);
    store.upsert_user(&user).await.expect("user");
    let (library, photos) = make_photo_library(user.id, &format!("{name}'s Photos"));
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("library");
    (user.id, library.id)
}

/// Land a photo of `size` bytes in `owner`'s library, taken at `taken_at`.
async fn land<S: Storage + ?Sized>(
    store: &S,
    owner: UserId,
    library: LibraryId,
    seed: u8,
    taken_at: OffsetDateTime,
) -> PhotoAsset {
    land_shaped(store, owner, library, seed, taken_at, |_| {}).await
}

/// [`land`], shaped by `shape` before it lands.
async fn land_shaped<S: Storage + ?Sized>(
    store: &S,
    owner: UserId,
    library: LibraryId,
    seed: u8,
    taken_at: OffsetDateTime,
    shape: impl FnOnce(&mut crate::photos::NewPhotoAsset),
) -> PhotoAsset {
    let upload = make_upload(library, seed, 100);
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let mut new = asset_from(owner, &upload, 100);
    new.asset.taken_at = taken_at;
    new.asset.taken_offset_minutes = None;
    new.asset.taken_month = crate::photo_sharing::month_of(taken_at, None);
    shape(&mut new);
    store
        .commit_photo_upload(upload.id, &new)
        .await
        .expect("commit");
    new.asset
}

async fn sees<S: Storage + ?Sized>(store: &S, user: UserId, work: WorkId) -> bool {
    let one = store
        .user_can_access_work(user, work)
        .await
        .expect("access");
    let many = store
        .accessible_work_ids(user, &[work])
        .await
        .expect("accessible")
        .contains(&work);
    assert_eq!(one, many, "both reads of access agree");
    one
}

async fn scope_ids<S: Storage + ?Sized>(
    store: &S,
    viewer: UserId,
    scope: PhotoScope,
) -> Vec<WorkId> {
    let mut out = Vec::new();
    for PhotoMonth { month, count } in store.photo_months(viewer, scope).await.expect("months") {
        let assets = store
            .photo_month_assets(viewer, scope, &month)
            .await
            .expect("month");
        assert_eq!(assets.len(), count as usize, "a month holds what it counts");
        out.extend(assets.into_iter().map(|a| a.work_id));
    }
    out
}

async fn photo_views_trash_and_edits<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "organize-owner", false).await;
    let (other, other_library) = photographer(store, "organize-other", false).await;
    let a = land(store, owner, library, 1, datetime!(2026-03-10 12:00 UTC)).await;
    let b = land(store, owner, library, 2, datetime!(2026-03-12 12:00 UTC)).await;
    let c = land(store, owner, library, 3, datetime!(2026-02-01 12:00 UTC)).await;
    let theirs = land(
        store,
        other,
        other_library,
        1,
        datetime!(2026-03-01 12:00 UTC),
    )
    .await;
    assert_eq!(a.owner_id, owner, "an asset says whose it is");

    let changed = store
        .change_photo_assets(
            owner,
            &[a.work_id, theirs.work_id],
            &PhotoChange::Favorite(true),
        )
        .await
        .expect("favorite");
    assert_eq!(
        changed
            .iter()
            .map(|x| (x.work_id, x.favorite))
            .collect::<Vec<_>>(),
        vec![(a.work_id, true)],
        "only the owner's own photos change"
    );
    assert!(
        !store
            .get_photo_asset(theirs.work_id)
            .await
            .expect("theirs")
            .expect("kept")
            .favorite
    );
    store
        .change_photo_assets(owner, &[b.work_id], &PhotoChange::Archived(true))
        .await
        .expect("archive");
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Timeline).await,
        vec![a.work_id, c.work_id],
        "the timeline leaves archived photos out"
    );
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Favorites).await,
        vec![a.work_id]
    );
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Archive).await,
        vec![b.work_id]
    );

    let before = store.photo_usage(library).await.expect("usage");
    let at = now();
    store
        .change_photo_assets(owner, &[a.work_id], &PhotoChange::Trash(at))
        .await
        .expect("trash");
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Trash).await,
        vec![a.work_id]
    );
    assert!(
        scope_ids(store, owner, PhotoScope::Favorites)
            .await
            .is_empty()
    );
    assert!(
        !scope_ids(store, owner, PhotoScope::Timeline)
            .await
            .contains(&a.work_id)
    );
    let usage = store.photo_usage(library).await.expect("usage");
    assert_eq!(
        (usage.stored_bytes, usage.reserved_bytes),
        (before.stored_bytes, before.reserved_bytes),
        "the trash counts toward the quota"
    );
    assert!(usage.trash_bytes > 0, "and says what of it is the trash");
    let unchanged = store
        .change_photo_assets(owner, &[a.work_id], &PhotoChange::Favorite(false))
        .await
        .expect("favorite trashed");
    assert!(
        unchanged[0].favorite,
        "nothing but restoring touches the trash"
    );
    let restored = store
        .change_photo_assets(owner, &[a.work_id, c.work_id], &PhotoChange::Restore)
        .await
        .expect("restore");
    assert!(restored.iter().all(|x| x.trashed_at.is_none()));
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Timeline).await,
        vec![a.work_id, c.work_id]
    );

    // Editing: one photo set to a moment and place, then both moved.
    let set = store
        .change_photo_assets(
            owner,
            &[c.work_id],
            &PhotoChange::Edit {
                taken: Some(TakenEdit::At {
                    taken_at: datetime!(2025-12-31 23:30 UTC),
                    offset_minutes: Some(60),
                }),
                location: Some(Some(PhotoLocation {
                    latitude: 48.85,
                    longitude: 2.35,
                    altitude: None,
                })),
            },
        )
        .await
        .expect("edit");
    assert_eq!(
        set[0].taken_month, "2026-01",
        "a photo's month is where it was taken"
    );
    assert_eq!(set[0].taken_offset_minutes, Some(60));
    assert_eq!(set[0].location.map(|l| l.latitude), Some(48.85));
    let work = store
        .get_work(c.work_id)
        .await
        .expect("work")
        .expect("kept");
    assert_eq!(
        (work.year, work.release_date.as_deref()),
        (Some(2026), Some("2026-01-01"))
    );
    let shifted = store
        .change_photo_assets(
            owner,
            &[a.work_id, c.work_id],
            &PhotoChange::Edit {
                taken: Some(TakenEdit::Shift(Duration::days(-40))),
                location: Some(None),
            },
        )
        .await
        .expect("shift");
    let by_id = |id| shifted.iter().find(|x| x.work_id == id).expect("shifted");
    assert_eq!(by_id(a.work_id).taken_at, datetime!(2026-01-29 12:00 UTC));
    assert_eq!(by_id(a.work_id).taken_month, "2026-01");
    assert_eq!(by_id(c.work_id).taken_month, "2025-11");
    assert!(shifted.iter().all(|x| x.location.is_none()));

    // Purging: only what's in the trash, and only the owner's.
    let queued_before = store.photo_file_removals(10_000).await.expect("queued");
    store
        .change_photo_assets(owner, &[a.work_id, b.work_id], &PhotoChange::Trash(at))
        .await
        .expect("trash");
    store
        .change_photo_assets(other, &[theirs.work_id], &PhotoChange::Trash(at))
        .await
        .expect("trash theirs");
    let purged = store
        .purge_trashed_photos(&TrashPurge::Owner {
            owner,
            works: Some(vec![a.work_id, c.work_id, theirs.work_id]),
        })
        .await
        .expect("purge chosen");
    assert_eq!(
        purged,
        vec![a.work_id],
        "only the owner's trashed photos go"
    );
    assert!(
        store
            .get_photo_asset(a.work_id)
            .await
            .expect("gone")
            .is_none()
    );
    assert!(
        store
            .get_photo_asset(c.work_id)
            .await
            .expect("kept")
            .is_some()
    );
    let files: Vec<String> = store
        .photo_file_removals(10_000)
        .await
        .expect("files")
        .into_iter()
        .filter(|f| !queued_before.contains(f))
        .collect();
    assert_eq!(
        files.len(),
        1,
        "a purged photo's file is queued for removal"
    );
    assert!(
        store
            .photo_usage(library)
            .await
            .expect("usage")
            .stored_bytes
            < before.stored_bytes,
        "purging frees what the photo took"
    );
    assert!(
        store
            .purge_trashed_photos(&TrashPurge::Expired(at))
            .await
            .expect("not yet")
            .is_empty(),
        "nothing expires before its time"
    );
    let mut expired = store
        .purge_trashed_photos(&TrashPurge::Expired(at + Duration::seconds(1)))
        .await
        .expect("expired");
    expired.sort_by_key(|w| w.into_uuid());
    let mut want = vec![b.work_id, theirs.work_id];
    want.sort_by_key(|w| w.into_uuid());
    assert_eq!(expired, want, "expired trash goes, everyone's");
    store
        .forget_photo_file_removals(&files)
        .await
        .expect("forget");
    let left = store.photo_file_removals(10_000).await.expect("files");
    assert!(files.iter().all(|f| !left.contains(f)));

    store.delete_user(owner).await.expect("delete");
    store.delete_user(other).await.expect("delete");
}

async fn album_members_see_its_items_and_nothing_else<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "album-owner", false).await;
    let (viewer, viewer_library) = photographer(store, "album-viewer", false).await;
    let (contributor, contributor_library) = photographer(store, "album-contributor", false).await;
    let (admin, _) = photographer(store, "album-admin", true).await;
    let shared = land(store, owner, library, 1, datetime!(2026-05-01 9:00 UTC)).await;
    let private = land(store, owner, library, 2, datetime!(2026-05-02 9:00 UTC)).await;
    let viewers_own = land(
        store,
        viewer,
        viewer_library,
        1,
        datetime!(2026-05-03 9:00 UTC),
    )
    .await;
    let added = land(
        store,
        contributor,
        contributor_library,
        1,
        datetime!(2026-04-01 9:00 UTC),
    )
    .await;

    let at = now();
    let album = PhotoAlbum {
        id: AlbumId::new(),
        owner_id: owner,
        title: "Trip".into(),
        description: Some("Spring".into()),
        cover_work_id: None,
        fidelity: None,
        created_at: at,
        updated_at: at,
        item_count: 0,
        member_count: 0,
    };
    store.create_photo_album(&album).await.expect("album");
    assert_eq!(
        store
            .add_photo_album_items(album.id, owner, &[shared.work_id, added.work_id], at)
            .await
            .expect("add"),
        vec![shared.work_id],
        "an owner adds only their own photos"
    );
    for (user, role) in [
        (viewer, AlbumRole::Viewer),
        (contributor, AlbumRole::Contributor),
    ] {
        store
            .set_photo_album_member(&AlbumMember {
                album_id: album.id,
                user_id: user,
                role,
                added_at: at,
            })
            .await
            .expect("member");
    }
    assert!(matches!(
        store
            .set_photo_album_member(&AlbumMember {
                album_id: album.id,
                user_id: owner,
                role: AlbumRole::Viewer,
                added_at: at,
            })
            .await,
        Err(crate::StorageError::Conflict(_))
    ));
    assert_eq!(
        store
            .add_photo_album_items(album.id, contributor, &[added.work_id, private.work_id], at)
            .await
            .expect("contribute"),
        vec![added.work_id],
        "a contributor adds their own photos, not the owner's"
    );
    assert!(
        matches!(
            store
                .add_photo_album_items(album.id, viewer, &[private.work_id], at)
                .await,
            Err(crate::StorageError::Conflict(_))
        ),
        "a viewer adds nothing"
    );

    for (user, access) in [
        (owner, Some(AlbumAccess::Owner)),
        (viewer, Some(AlbumAccess::Viewer)),
        (contributor, Some(AlbumAccess::Contributor)),
        (admin, None),
    ] {
        assert_eq!(
            store
                .photo_album_access(album.id, user)
                .await
                .expect("access"),
            access
        );
    }
    // Membership grants exactly the album's items.
    for user in [viewer, contributor] {
        assert!(sees(store, user, shared.work_id).await);
        assert!(sees(store, user, added.work_id).await);
        assert!(
            !sees(store, user, private.work_id).await,
            "never the rest of the library"
        );
    }
    assert!(
        sees(store, owner, added.work_id).await,
        "the owner sees what members add"
    );
    assert!(!sees(store, owner, viewers_own.work_id).await);
    for work in [shared.work_id, added.work_id, private.work_id] {
        assert!(
            !sees(store, admin, work).await,
            "an administrator who isn't a member sees nothing"
        );
    }
    assert_eq!(
        scope_ids(store, viewer, PhotoScope::Album(album.id)).await,
        vec![shared.work_id, added.work_id]
    );
    assert!(
        scope_ids(store, admin, PhotoScope::Album(album.id))
            .await
            .is_empty()
    );
    assert!(
        !scope_ids(store, viewer, PhotoScope::Timeline)
            .await
            .contains(&shared.work_id),
        "an album stays out of a member's own timeline"
    );
    let albums = store.photo_albums_for(viewer).await.expect("albums");
    assert_eq!(
        albums.iter().map(|a| a.id).collect::<Vec<_>>(),
        vec![album.id]
    );
    assert_eq!((albums[0].item_count, albums[0].member_count), (2, 2));
    assert!(
        store
            .photo_albums_for(admin)
            .await
            .expect("albums")
            .is_empty()
    );
    assert_eq!(
        store
            .photo_album_cover(album.id, viewer)
            .await
            .expect("cover")
            .map(|c| c.work_id),
        Some(shared.work_id),
        "the cover is the newest photo unless one is chosen"
    );
    let updated = store
        .update_photo_album(&PhotoAlbum {
            title: "Spring trip".into(),
            cover_work_id: Some(added.work_id),
            updated_at: now(),
            ..album.clone()
        })
        .await
        .expect("update");
    assert_eq!(updated.title, "Spring trip");
    assert_eq!(
        store
            .photo_album_cover(album.id, viewer)
            .await
            .expect("cover")
            .map(|c| c.work_id),
        Some(added.work_id)
    );
    assert!(matches!(
        store
            .update_photo_album(&PhotoAlbum {
                cover_work_id: Some(private.work_id),
                ..album.clone()
            })
            .await,
        Err(crate::StorageError::InvalidInput(_))
    ));

    // A trashed photo is hidden from shared views, and back once restored.
    store
        .change_photo_assets(owner, &[shared.work_id], &PhotoChange::Trash(now()))
        .await
        .expect("trash");
    assert!(!sees(store, viewer, shared.work_id).await);
    assert_eq!(
        scope_ids(store, viewer, PhotoScope::Album(album.id)).await,
        vec![added.work_id]
    );
    assert_eq!(
        store
            .get_photo_album(album.id)
            .await
            .expect("album")
            .expect("kept")
            .item_count,
        1
    );
    store
        .change_photo_assets(owner, &[shared.work_id], &PhotoChange::Restore)
        .await
        .expect("restore");
    assert!(sees(store, viewer, shared.work_id).await);

    // Activity: who added what, and who joined.
    let activity = store
        .photo_album_activity(album.id, 50)
        .await
        .expect("activity");
    let kinds: Vec<_> = activity.iter().map(|a| (a.kind, a.actor_id)).collect();
    assert!(kinds.contains(&(AlbumActivityKind::Added, owner)));
    assert!(kinds.contains(&(AlbumActivityKind::Added, contributor)));
    assert!(kinds.contains(&(AlbumActivityKind::Joined, viewer)));
    let contributed = activity
        .iter()
        .find(|a| a.kind == AlbumActivityKind::Added && a.actor_id == contributor)
        .expect("contributed");
    assert_eq!(
        (contributed.work_ids.clone(), contributed.item_count),
        (vec![added.work_id], 1)
    );

    // Taking an item out takes it from members.
    assert!(
        matches!(
            store
                .remove_photo_album_items(album.id, viewer, &[added.work_id])
                .await,
            Err(crate::StorageError::Conflict(_))
        ),
        "a viewer takes out nothing"
    );
    // A contributor who leaves takes what they added, and loses the rest.
    let left = store
        .remove_photo_album_member(album.id, contributor, now())
        .await
        .expect("leave");
    assert_eq!(left.map(|m| m.role), Some(AlbumRole::Contributor));
    assert!(
        !sees(store, contributor, shared.work_id).await,
        "an ex-member loses access"
    );
    assert!(
        !sees(store, owner, added.work_id).await,
        "what a member added leaves with them"
    );
    assert!(!sees(store, viewer, added.work_id).await);
    assert_eq!(
        store
            .photo_album_access(album.id, contributor)
            .await
            .expect("access"),
        None
    );
    store
        .remove_photo_album_member(album.id, viewer, now())
        .await
        .expect("remove");
    assert!(!sees(store, viewer, shared.work_id).await);
    assert!(
        scope_ids(store, viewer, PhotoScope::Album(album.id))
            .await
            .is_empty()
    );
    assert!(
        store
            .photo_album_activity(album.id, 50)
            .await
            .expect("activity")
            .iter()
            .any(|a| a.kind == AlbumActivityKind::Left && a.actor_id == viewer)
    );

    assert_eq!(
        store
            .delete_photo_album(album.id)
            .await
            .expect("delete")
            .map(|a| a.id),
        Some(album.id)
    );
    assert!(
        store
            .get_photo_asset(shared.work_id)
            .await
            .expect("kept")
            .is_some(),
        "an album's photos outlive it"
    );
    for user in [owner, viewer, contributor, admin] {
        store.delete_user(user).await.expect("delete");
    }
}

async fn partner_sees_the_library_from_the_shared_date<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "partner-owner", false).await;
    let (partner, partner_library) = photographer(store, "partner-partner", false).await;
    let (stranger, _) = photographer(store, "partner-stranger", true).await;
    let old = land(store, owner, library, 1, datetime!(2020-01-01 0:00 UTC)).await;
    let new = land(store, owner, library, 2, datetime!(2024-06-01 0:00 UTC)).await;
    let archived = land(store, owner, library, 3, datetime!(2024-07-01 0:00 UTC)).await;
    let trashed = land(store, owner, library, 4, datetime!(2024-08-01 0:00 UTC)).await;
    let mine = land(
        store,
        partner,
        partner_library,
        1,
        datetime!(2024-09-01 0:00 UTC),
    )
    .await;
    store
        .change_photo_assets(owner, &[archived.work_id], &PhotoChange::Archived(true))
        .await
        .expect("archive");
    store
        .change_photo_assets(owner, &[trashed.work_id], &PhotoChange::Trash(now()))
        .await
        .expect("trash");

    assert!(matches!(
        store
            .set_partner_share(&PartnerShare {
                owner_id: owner,
                partner_id: owner,
                since: None,
                in_timeline: false,
                created_at: now(),
                people: Vec::new(),
            })
            .await,
        Err(crate::StorageError::InvalidInput(_))
    ));
    let share = store
        .set_partner_share(&PartnerShare {
            owner_id: owner,
            partner_id: partner,
            since: Some(datetime!(2024-01-01 0:00 UTC)),
            in_timeline: true,
            created_at: now(),
            people: Vec::new(),
        })
        .await
        .expect("share");
    assert!(
        !share.in_timeline,
        "the partner chooses whether it joins their timeline"
    );
    assert!(sees(store, partner, new.work_id).await);
    assert!(
        !sees(store, partner, old.work_id).await,
        "nothing from before the date"
    );
    assert!(!sees(store, partner, archived.work_id).await);
    assert!(!sees(store, partner, trashed.work_id).await);
    assert!(
        !sees(store, owner, mine.work_id).await,
        "sharing goes one way"
    );
    assert!(!sees(store, stranger, new.work_id).await);
    assert_eq!(
        scope_ids(store, partner, PhotoScope::Partner(owner)).await,
        vec![new.work_id]
    );
    assert!(
        scope_ids(store, stranger, PhotoScope::Partner(owner))
            .await
            .is_empty()
    );
    assert_eq!(
        scope_ids(store, partner, PhotoScope::Timeline).await,
        vec![mine.work_id],
        "not merged until the partner says so"
    );
    let merged = store
        .set_partner_share_in_timeline(owner, partner, true)
        .await
        .expect("merge")
        .expect("share");
    assert!(merged.in_timeline);
    assert_eq!(
        scope_ids(store, partner, PhotoScope::Timeline).await,
        vec![mine.work_id, new.work_id]
    );
    let timeline = store
        .photo_month_assets(partner, PhotoScope::Timeline, "2024-06")
        .await
        .expect("month");
    assert_eq!(
        timeline[0].owner_id, owner,
        "merged photos say whose they are"
    );
    assert!(
        store
            .change_photo_assets(partner, &[new.work_id], &PhotoChange::Favorite(true))
            .await
            .expect("partner changes")
            .is_empty(),
        "a partner can't change the owner's photos"
    );
    assert_eq!(store.partner_shares_to(partner).await.expect("to").len(), 1);
    // Sharing again from another date keeps the partner's choice.
    let again = store
        .set_partner_share(&PartnerShare {
            since: None,
            ..share.clone()
        })
        .await
        .expect("again");
    assert!(again.in_timeline);
    assert!(sees(store, partner, old.work_id).await);
    assert_eq!(
        store
            .delete_partner_share(owner, stranger)
            .await
            .expect("not theirs"),
        None
    );
    assert!(
        store
            .delete_partner_share(owner, partner)
            .await
            .expect("stop")
            .is_some()
    );
    assert!(!sees(store, partner, new.work_id).await);
    assert_eq!(
        scope_ids(store, partner, PhotoScope::Timeline).await,
        vec![mine.work_id]
    );
    for user in [owner, partner, stranger] {
        store.delete_user(user).await.expect("delete");
    }
}

async fn share_links_show_only_their_photos<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "link-owner", false).await;
    let (member, member_library) = photographer(store, "link-member", false).await;
    let shown = land(store, owner, library, 1, datetime!(2026-06-01 0:00 UTC)).await;
    let hidden = land(store, owner, library, 2, datetime!(2026-06-02 0:00 UTC)).await;
    let someone_elses = land(
        store,
        member,
        member_library,
        1,
        datetime!(2026-06-03 0:00 UTC),
    )
    .await;
    let at = now();
    let link = ShareLink {
        id: ShareLinkId::new(),
        owner_id: owner,
        album_id: None,
        title: Some("Beach".into()),
        created_at: at,
        expires_at: Some(at + Duration::days(7)),
        password_hash: Some("hash".into()),
        allow_download: false,
        item_count: 0,
    };
    store
        .create_share_link(&link, &[shown.work_id, someone_elses.work_id])
        .await
        .expect("link");
    let stored = store
        .get_share_link(link.id)
        .await
        .expect("get")
        .expect("stored");
    assert_eq!(stored.item_count, 1);
    assert_eq!(stored.password_hash.as_deref(), Some("hash"));
    assert!(stored.live_at(at) && !stored.live_at(at + Duration::days(8)));
    assert_eq!(
        store
            .share_link_assets(link.id)
            .await
            .expect("assets")
            .iter()
            .map(|a| a.work_id)
            .collect::<Vec<_>>(),
        vec![shown.work_id],
        "a link shows only its owner's photos it was made with"
    );
    for (work, shows) in [
        (shown.work_id, true),
        (hidden.work_id, false),
        (someone_elses.work_id, false),
    ] {
        assert_eq!(
            store
                .share_link_asset(link.id, work)
                .await
                .expect("asset")
                .is_some(),
            shows
        );
    }
    store
        .change_photo_assets(owner, &[shown.work_id], &PhotoChange::Trash(at))
        .await
        .expect("trash");
    assert!(
        store
            .share_link_asset(link.id, shown.work_id)
            .await
            .expect("asset")
            .is_none(),
        "a link doesn't show the trash"
    );
    store
        .change_photo_assets(owner, &[shown.work_id], &PhotoChange::Restore)
        .await
        .expect("restore");

    // An album's link shows the album as it is now.
    let album = PhotoAlbum {
        id: AlbumId::new(),
        owner_id: owner,
        title: "Linked".into(),
        description: None,
        cover_work_id: None,
        fidelity: None,
        created_at: at,
        updated_at: at,
        item_count: 0,
        member_count: 0,
    };
    store.create_photo_album(&album).await.expect("album");
    let album_link = ShareLink {
        id: ShareLinkId::new(),
        album_id: Some(album.id),
        title: None,
        expires_at: None,
        password_hash: None,
        allow_download: true,
        ..link.clone()
    };
    assert!(matches!(
        store
            .create_share_link(
                &ShareLink {
                    id: ShareLinkId::new(),
                    owner_id: member,
                    ..album_link.clone()
                },
                &[]
            )
            .await,
        Err(crate::StorageError::InvalidInput(_))
    ));
    store
        .create_share_link(&album_link, &[hidden.work_id])
        .await
        .expect("album link");
    assert!(
        store
            .share_link_assets(album_link.id)
            .await
            .expect("empty")
            .is_empty()
    );
    store
        .add_photo_album_items(album.id, owner, &[hidden.work_id], at)
        .await
        .expect("add");
    assert_eq!(
        store
            .share_link_assets(album_link.id)
            .await
            .expect("assets")
            .iter()
            .map(|a| a.work_id)
            .collect::<Vec<_>>(),
        vec![hidden.work_id]
    );
    let links = store.share_links_of(owner).await.expect("links");
    assert_eq!(links.len(), 2);
    let updated = store
        .update_share_link(&ShareLink {
            expires_at: None,
            allow_download: true,
            password_hash: None,
            ..stored.clone()
        })
        .await
        .expect("update");
    assert_eq!(updated.expires_at, None);
    assert!(updated.allow_download);
    assert_eq!(
        updated.password_hash.as_deref(),
        Some("hash"),
        "a link's password is set once"
    );
    assert!(
        store
            .delete_share_link(link.id)
            .await
            .expect("delete")
            .is_some()
    );
    assert!(store.get_share_link(link.id).await.expect("gone").is_none());
    assert!(
        store
            .share_link_assets(link.id)
            .await
            .expect("none")
            .is_empty(),
        "a deleted link shows nothing"
    );
    store.delete_photo_album(album.id).await.expect("album");
    assert!(
        store
            .get_share_link(album_link.id)
            .await
            .expect("gone")
            .is_none(),
        "an album's links go with it"
    );
    for user in [owner, member] {
        store.delete_user(user).await.expect("delete");
    }
}

/// A grant is checked as it's written: a change made from an earlier read
/// can't undo a share stopped or replaced since, nor add to an album or take
/// from it for someone removed or made a viewer since.
async fn grants_are_checked_as_they_are_written<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "commit-owner", false).await;
    let (first, _) = photographer(store, "commit-first", false).await;
    let (second, _) = photographer(store, "commit-second", false).await;
    let (contributor, contributor_library) = photographer(store, "commit-contributor", false).await;
    let at = now();
    let share = |partner| PartnerShare {
        owner_id: owner,
        partner_id: partner,
        since: None,
        in_timeline: false,
        created_at: at,
        people: Vec::new(),
    };

    // Who a share is limited to, changed from a read made before it stopped.
    store.set_partner_share(&share(first)).await.expect("share");
    store
        .delete_partner_share(owner, first)
        .await
        .expect("stop");
    assert!(
        store
            .set_partner_share_people(owner, first, &[])
            .await
            .expect("people")
            .is_none()
    );
    assert!(
        store
            .partner_share_of(owner)
            .await
            .expect("share")
            .is_none(),
        "a stopped share stays stopped"
    );
    // Or before it went to someone else.
    let since = datetime!(2026-01-01 0:00 UTC);
    store
        .set_partner_share(&PartnerShare {
            since: Some(since),
            ..share(second)
        })
        .await
        .expect("replace");
    assert!(
        store
            .set_partner_share_people(owner, first, &[])
            .await
            .expect("people")
            .is_none()
    );
    let shared = store
        .partner_share_of(owner)
        .await
        .expect("share")
        .expect("there");
    assert_eq!(
        (shared.partner_id, shared.since),
        (second, Some(since)),
        "a replaced share stays replaced"
    );
    store
        .set_partner_share_in_timeline(owner, second, true)
        .await
        .expect("timeline");
    let changed = store
        .set_partner_share_people(owner, second, &[])
        .await
        .expect("people")
        .expect("still theirs");
    assert_eq!(
        (changed.partner_id, changed.since, changed.in_timeline),
        (second, Some(since), true),
        "the rest of the share stays"
    );

    let mine = land(store, owner, library, 41, at).await;
    let theirs = land(store, contributor, contributor_library, 42, at).await;
    let album = PhotoAlbum {
        id: AlbumId::new(),
        owner_id: owner,
        title: "Checked".into(),
        description: None,
        cover_work_id: None,
        fidelity: None,
        created_at: at,
        updated_at: at,
        item_count: 0,
        member_count: 0,
    };
    store.create_photo_album(&album).await.expect("album");
    store
        .add_photo_album_items(album.id, owner, &[mine.work_id], at)
        .await
        .expect("mine");
    let member = |role| AlbumMember {
        album_id: album.id,
        user_id: contributor,
        role,
        added_at: at,
    };
    store
        .set_photo_album_member(&member(AlbumRole::Contributor))
        .await
        .expect("contributor");
    // Taken off the album after they were checked as a contributor.
    store
        .remove_photo_album_member(album.id, contributor, at)
        .await
        .expect("removed");
    assert!(matches!(
        store
            .add_photo_album_items(album.id, contributor, &[theirs.work_id], at)
            .await,
        Err(crate::StorageError::NotFound)
    ));
    // Or made a viewer.
    store
        .set_photo_album_member(&member(AlbumRole::Viewer))
        .await
        .expect("viewer");
    assert!(matches!(
        store
            .add_photo_album_items(album.id, contributor, &[theirs.work_id], at)
            .await,
        Err(crate::StorageError::Conflict(_))
    ));
    assert!(matches!(
        store
            .remove_photo_album_items(album.id, contributor, &[mine.work_id])
            .await,
        Err(crate::StorageError::Conflict(_))
    ));
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Album(album.id)).await,
        vec![mine.work_id],
        "nothing of theirs landed"
    );
    // A contributor again, they take out only what they added.
    store
        .set_photo_album_member(&member(AlbumRole::Contributor))
        .await
        .expect("contributor again");
    store
        .add_photo_album_items(album.id, contributor, &[theirs.work_id], at)
        .await
        .expect("theirs");
    assert_eq!(
        store
            .remove_photo_album_items(album.id, contributor, &[mine.work_id, theirs.work_id])
            .await
            .expect("take out"),
        vec![theirs.work_id]
    );
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Album(album.id)).await,
        vec![mine.work_id]
    );
}

/// A burst whose cover is purged from the trash comes out from behind it,
/// under a cover of what's left, and a frame left alone stands on its own.
async fn purging_a_burst_cover_brings_out_its_frames<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "burst-purger", false).await;
    let at = datetime!(2026-04-02 9:30 UTC);
    let mut frames = Vec::new();
    for n in 0..3u8 {
        frames.push(
            land_shaped(
                store,
                owner,
                library,
                51 + n,
                at + Duration::seconds(i64::from(n)),
                |new| {
                    new.asset.burst_id = Some("BURST20260402093000000".into());
                    new.asset.burst_pick = n == 1;
                },
            )
            .await
            .work_id,
        );
    }
    let (first, picked, last) = (frames[0], frames[1], frames[2]);
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Timeline).await,
        vec![picked]
    );

    let purge = |work: WorkId| async move {
        store
            .change_photo_assets(owner, &[work], &PhotoChange::Trash(now()))
            .await
            .expect("trash");
        store
            .purge_trashed_photos(&TrashPurge::Owner {
                owner,
                works: Some(vec![work]),
            })
            .await
            .expect("purge")
    };
    assert_eq!(purge(picked).await, vec![picked]);
    assert!(
        scope_ids(store, owner, PhotoScope::Timeline)
            .await
            .is_empty(),
        "the rest of the burst is still in the trash"
    );
    assert_eq!(
        store
            .photo_burst(first)
            .await
            .expect("burst")
            .iter()
            .map(|a| a.work_id)
            .collect::<Vec<_>>(),
        vec![first, last]
    );
    assert_eq!(purge(first).await, vec![first]);
    assert_eq!(
        burst_of(store, last).await,
        vec![last],
        "the last frame stands alone"
    );
    store
        .change_photo_assets(owner, &[last], &PhotoChange::Restore)
        .await
        .expect("restore");
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Timeline).await,
        vec![last]
    );
}

/// Three frames of one burst, the middle one the camera's pick, landed in
/// `owner`'s library from `seed` on.
async fn burst<S: Storage + ?Sized>(
    store: &S,
    owner: UserId,
    library: LibraryId,
    seed: u8,
    name: &str,
) -> [WorkId; 3] {
    let at = datetime!(2026-04-03 9:30 UTC);
    let mut frames = Vec::new();
    for n in 0..3u8 {
        frames.push(
            land_shaped(
                store,
                owner,
                library,
                seed + n,
                at + Duration::seconds(i64::from(n)),
                |new| {
                    new.asset.burst_id = Some(name.into());
                    new.asset.burst_pick = n == 1;
                },
            )
            .await
            .work_id,
        );
    }
    [frames[0], frames[1], frames[2]]
}

async fn burst_of<S: Storage + ?Sized>(store: &S, cover: WorkId) -> Vec<WorkId> {
    store
        .photo_burst(cover)
        .await
        .expect("burst")
        .iter()
        .map(|a| a.work_id)
        .collect()
}

/// Trashing a burst's cover trashes the burst, so its frames don't come out
/// again when the cover is purged; restoring it restores them.
async fn a_burst_goes_to_the_trash_and_back_whole<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "burst-trasher", false).await;
    let [first, cover, last] = burst(store, owner, library, 61, "BURST20260403093000000").await;
    store
        .change_photo_assets(owner, &[cover], &PhotoChange::Trash(now()))
        .await
        .expect("trash");
    assert!(
        scope_ids(store, owner, PhotoScope::Timeline)
            .await
            .is_empty()
    );
    store
        .change_photo_assets(owner, &[cover], &PhotoChange::Restore)
        .await
        .expect("restore");
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Timeline).await,
        vec![cover]
    );
    assert_eq!(burst_of(store, cover).await, vec![cover, first, last]);

    store
        .change_photo_assets(owner, &[cover], &PhotoChange::Trash(now()))
        .await
        .expect("trash");
    let mut purged = store
        .purge_trashed_photos(&TrashPurge::Owner { owner, works: None })
        .await
        .expect("purge");
    purged.sort_by_key(|w| w.into_uuid());
    let mut all = vec![first, cover, last];
    all.sort_by_key(|w| w.into_uuid());
    assert_eq!(purged, all, "the burst goes for good, frames and all");
    assert!(
        scope_ids(store, owner, PhotoScope::Timeline)
            .await
            .is_empty()
    );
}

/// A burst's cover or frame moving into the Locked Folder alone leaves no
/// frame behind a cover on the other side, and resetting the folder leaves
/// the burst outside standing.
async fn a_burst_stays_whole_on_each_side_of_the_locked_folder<S: Storage + ?Sized>(store: &S) {
    use super::photo_vault::move_in;

    let (owner, library) = photographer(store, "burst-locker", false).await;
    let [first, cover, last] = burst(store, owner, library, 71, "BURST20260403093000001").await;
    move_in(store, cover, true).await;
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Timeline).await,
        vec![first],
        "the earliest frame left outside stands for it"
    );
    assert_eq!(burst_of(store, first).await, vec![first, last]);
    assert_eq!(burst_of(store, cover).await, vec![cover]);

    move_in(store, first, true).await;
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Timeline).await,
        vec![last],
        "the last frame outside stands alone"
    );
    assert_eq!(
        burst_of(store, cover).await,
        vec![cover, first],
        "inside, the pick stands for what's there"
    );

    move_in(store, cover, false).await;
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Timeline).await,
        vec![cover]
    );
    assert_eq!(burst_of(store, cover).await, vec![cover, last]);
    let locked: Vec<WorkId> = store
        .locked_photo_assets(library)
        .await
        .expect("locked")
        .iter()
        .map(|a| a.work_id)
        .collect();
    assert_eq!(locked, vec![first], "the frame left inside stands alone");

    move_in(store, first, false).await;
    move_in(store, cover, true).await;
    store
        .reset_photo_locked_folder(library)
        .await
        .expect("reset");
    assert_eq!(
        scope_ids(store, owner, PhotoScope::Timeline).await,
        vec![first]
    );
    assert_eq!(burst_of(store, first).await, vec![first, last]);
}
