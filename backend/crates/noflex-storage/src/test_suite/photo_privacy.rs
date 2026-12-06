// SPDX-License-Identifier: AGPL-3.0-only
//
// Conformance checks for where photos were taken, as sharing shows it: an
// album's members and a partner see it only where its owner turned it on,
// and the owner always does. Also the reads a full export takes.

use noflex_core::{AlbumId, LibraryId, UserId, WorkId};
use time::{OffsetDateTime, macros::datetime};

use super::{asset_from, make_photo_library, make_upload, make_user};
use crate::{
    photo_sharing::{AlbumMember, AlbumRole, PartnerShare, PhotoAlbum, PhotoChange},
    photos::{PhotoAsset, PhotoLocation},
    store::Storage,
};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    location_is_shown_only_where_its_owner_shares_it(store).await;
    an_export_reads_the_whole_library_and_its_albums(store).await;
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .expect("whole second")
}

async fn photographer<S: Storage + ?Sized>(store: &S, name: &str) -> (UserId, LibraryId) {
    let user = make_user(name, false);
    store.upsert_user(&user).await.expect("user");
    let (library, photos) = make_photo_library(user.id, &format!("{name}'s Photos"));
    store
        .create_photo_library(&library, &photos)
        .await
        .expect("library");
    (user.id, library.id)
}

async fn land<S: Storage + ?Sized>(
    store: &S,
    owner: UserId,
    library: LibraryId,
    seed: u8,
    taken_at: OffsetDateTime,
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
    new.asset.location = Some(PhotoLocation {
        latitude: 48.85,
        longitude: 2.35,
        altitude: None,
    });
    store
        .commit_photo_upload(upload.id, &new)
        .await
        .expect("commit");
    new.asset
}

async fn album<S: Storage + ?Sized>(store: &S, owner: UserId, title: &str) -> AlbumId {
    let at = now();
    let album = PhotoAlbum {
        id: AlbumId::new(),
        owner_id: owner,
        title: title.into(),
        description: None,
        cover_work_id: None,
        fidelity: None,
        created_at: at,
        updated_at: at,
        item_count: 0,
        member_count: 0,
    };
    store.create_photo_album(&album).await.expect("album");
    album.id
}

async fn shown<S: Storage + ?Sized>(store: &S, viewer: UserId, work: WorkId) -> bool {
    store
        .photo_location_shown(viewer, work)
        .await
        .expect("location shown")
}

async fn location_is_shown_only_where_its_owner_shares_it<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "privacy-owner").await;
    let (member, member_library) = photographer(store, "privacy-member").await;
    let (partner, _) = photographer(store, "privacy-partner").await;
    let (stranger, _) = photographer(store, "privacy-stranger").await;
    let in_album = land(store, owner, library, 1, datetime!(2026-05-01 9:00 UTC)).await;
    let elsewhere = land(store, owner, library, 2, datetime!(2026-05-02 9:00 UTC)).await;
    let archived = land(store, owner, library, 3, datetime!(2026-05-03 9:00 UTC)).await;
    let contributed = land(
        store,
        member,
        member_library,
        1,
        datetime!(2026-05-04 9:00 UTC),
    )
    .await;
    store
        .change_photo_assets(owner, &[archived.work_id], &PhotoChange::Archived(true))
        .await
        .expect("archive");

    let trip = album(store, owner, "Privacy trip").await;
    store
        .add_photo_album_items(trip, owner, &[in_album.work_id], now())
        .await
        .expect("add");
    store
        .set_photo_album_member(&AlbumMember {
            album_id: trip,
            user_id: member,
            role: AlbumRole::Contributor,
            added_at: now(),
        })
        .await
        .expect("member");
    store
        .add_photo_album_items(trip, member, &[contributed.work_id], now())
        .await
        .expect("contribute");

    for work in [in_album.work_id, elsewhere.work_id, archived.work_id] {
        assert!(
            shown(store, owner, work).await,
            "an owner always sees their own"
        );
    }
    assert!(
        !store
            .photo_album_shares_location(trip)
            .await
            .expect("album flag"),
        "an album starts without location"
    );
    assert!(
        !shown(store, member, in_album.work_id).await,
        "a member doesn't see it until it's shared"
    );
    assert!(
        !shown(store, owner, contributed.work_id).await,
        "nor does the album's owner see a contributor's"
    );
    store
        .set_photo_album_shares_location(trip, true)
        .await
        .expect("share location");
    assert!(shown(store, member, in_album.work_id).await);
    assert!(shown(store, owner, contributed.work_id).await);
    assert!(
        !shown(store, member, elsewhere.work_id).await,
        "only the album's photos"
    );
    assert!(!shown(store, stranger, in_album.work_id).await);
    assert!(matches!(
        store
            .set_photo_album_shares_location(AlbumId::new(), true)
            .await,
        Err(crate::StorageError::NotFound)
    ));

    // A partner share starts without it, and keeps it while it's the same
    // partner's.
    store
        .set_partner_share(&PartnerShare {
            owner_id: owner,
            partner_id: partner,
            since: None,
            in_timeline: false,
            created_at: now(),
            people: Vec::new(),
        })
        .await
        .expect("share");
    assert!(
        !store
            .partner_share_shows_location(owner)
            .await
            .expect("flag")
    );
    assert!(!shown(store, partner, elsewhere.work_id).await);
    assert!(
        store
            .set_partner_share_location(owner, stranger, true)
            .await
            .expect("not theirs")
            .is_none(),
        "only the partner shared with"
    );
    assert!(!shown(store, partner, elsewhere.work_id).await);
    let share = store
        .set_partner_share_location(owner, partner, true)
        .await
        .expect("set")
        .expect("shared");
    assert_eq!(share.partner_id, partner);
    assert!(shown(store, partner, elsewhere.work_id).await);
    assert!(
        !shown(store, partner, archived.work_id).await,
        "a partner sees no archived photo, nor where it was"
    );
    store
        .set_partner_share(&PartnerShare {
            since: Some(datetime!(2026-05-02 0:00 UTC)),
            ..share.clone()
        })
        .await
        .expect("narrow");
    assert!(
        store
            .partner_share_shows_location(owner)
            .await
            .expect("kept")
    );
    assert!(
        !shown(store, partner, in_album.work_id).await,
        "before the share's date it's not shared at all"
    );
    store
        .set_partner_share(&PartnerShare {
            partner_id: stranger,
            ..share
        })
        .await
        .expect("new partner");
    assert!(
        !store
            .partner_share_shows_location(owner)
            .await
            .expect("reset"),
        "a new partner starts without it"
    );
    assert!(!shown(store, stranger, elsewhere.work_id).await);

    // The trash is its owner's alone, location and all.
    store
        .change_photo_assets(owner, &[in_album.work_id], &PhotoChange::Trash(now()))
        .await
        .expect("trash");
    assert!(!shown(store, member, in_album.work_id).await);
    assert!(shown(store, owner, in_album.work_id).await);
}

async fn an_export_reads_the_whole_library_and_its_albums<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "export-owner").await;
    let (member, member_library) = photographer(store, "export-member").await;
    let first = land(store, owner, library, 1, datetime!(2025-01-01 9:00 UTC)).await;
    let archived = land(store, owner, library, 2, datetime!(2025-06-01 9:00 UTC)).await;
    let trashed = land(store, owner, library, 3, datetime!(2025-07-01 9:00 UTC)).await;
    let theirs = land(
        store,
        member,
        member_library,
        1,
        datetime!(2025-02-01 9:00 UTC),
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
    let ids: Vec<WorkId> = store
        .photo_library_assets(library)
        .await
        .expect("library")
        .into_iter()
        .map(|asset| asset.work_id)
        .collect();
    assert_eq!(
        ids,
        vec![first.work_id, archived.work_id],
        "archived photos go too, oldest first; the trash doesn't"
    );

    let empty = album(store, owner, "Export empty").await;
    let shared = album(store, owner, "Export shared").await;
    store
        .add_photo_album_items(shared, owner, &[archived.work_id, first.work_id], now())
        .await
        .expect("add");
    store
        .set_photo_album_member(&AlbumMember {
            album_id: shared,
            user_id: member,
            role: AlbumRole::Contributor,
            added_at: now(),
        })
        .await
        .expect("member");
    store
        .add_photo_album_items(shared, member, &[theirs.work_id], now())
        .await
        .expect("contribute");
    let albums = store.photo_own_album_items(owner).await.expect("albums");
    assert_eq!(albums.len(), 2);
    assert_eq!(albums[0], (empty, Vec::new()));
    assert_eq!(albums[1].0, shared);
    let mut held = albums[1].1.clone();
    held.sort_by_key(|work| work.into_uuid());
    let mut expected = vec![archived.work_id, first.work_id];
    expected.sort_by_key(|work| work.into_uuid());
    assert_eq!(held, expected, "only the owner's own photos");
    assert!(
        store
            .photo_own_album_items(member)
            .await
            .expect("member's")
            .is_empty(),
        "a member owns none of them"
    );
}
