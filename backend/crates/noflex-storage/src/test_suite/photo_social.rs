// SPDX-License-Identifier: AGPL-3.0-only
//
// Conformance for likes and comments in shared albums: only the album's
// people reach them, a photo's follow the photo in and out of view, a former
// member's comments stay, and an erased account takes its own with it.

use noflex_core::{AlbumCommentId, AlbumId, LibraryId, ShareLinkId, UserId, WorkId};
use time::{Duration, OffsetDateTime};

use super::{asset_from, make_photo_library, make_upload, make_user};
use crate::{
    error::StorageError,
    photo_sharing::{
        AlbumActivityKind, AlbumMember, AlbumRole, PhotoAlbum, PhotoChange, ShareLink,
    },
    photo_social::{AlbumComment, MAX_COMMENT_CHARS},
    store::Storage,
};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    only_an_albums_people_like_and_comment(store).await;
    a_photos_likes_and_comments_follow_the_photo(store).await;
    a_former_members_comments_stay_and_likes_rest(store).await;
    unread_is_what_others_did_since_each_last_looked(store).await;
    unread_batch_omits_hidden_albums_and_keeps_each_cutoff(store).await;
    an_erased_account_takes_its_likes_and_comments(store).await;
    a_link_shows_comments_only_when_its_owner_says(store).await;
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

async fn land<S: Storage + ?Sized>(
    store: &S,
    owner: UserId,
    library: LibraryId,
    seed: u8,
) -> WorkId {
    let upload = make_upload(library, seed, 100);
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let new = asset_from(owner, &upload, 100);
    store
        .commit_photo_upload(upload.id, &new)
        .await
        .expect("commit");
    new.work.id
}

/// An album of `owner`'s holding `works`, shared with `members`.
pub(super) async fn shared_album<S: Storage + ?Sized>(
    store: &S,
    owner: UserId,
    works: &[WorkId],
    members: &[(UserId, AlbumRole)],
    at: OffsetDateTime,
) -> AlbumId {
    let album = PhotoAlbum {
        id: AlbumId::new(),
        owner_id: owner,
        title: "Shared".into(),
        description: None,
        cover_work_id: None,
        fidelity: None,
        created_at: at,
        updated_at: at,
        item_count: 0,
        member_count: 0,
    };
    store.create_photo_album(&album).await.expect("album");
    if !works.is_empty() {
        store
            .add_photo_album_items(album.id, owner, works, at)
            .await
            .expect("add");
    }
    for (user, role) in members {
        store
            .set_photo_album_member(&AlbumMember {
                album_id: album.id,
                user_id: *user,
                role: *role,
                added_at: at,
            })
            .await
            .expect("member");
    }
    album.id
}

pub(super) fn comment(
    album: AlbumId,
    work: Option<WorkId>,
    author: UserId,
    body: &str,
    at: OffsetDateTime,
) -> AlbumComment {
    AlbumComment {
        id: AlbumCommentId::new(),
        album_id: album,
        work_id: work,
        author_id: author,
        body: body.into(),
        at,
        former_member: false,
        album_owner_id: author,
    }
}

async fn likers<S: Storage + ?Sized>(
    store: &S,
    album: AlbumId,
    work: Option<WorkId>,
    viewer: UserId,
) -> Vec<UserId> {
    store
        .photo_album_likes(album, work, viewer)
        .await
        .expect("likes")
        .into_iter()
        .map(|like| like.user_id)
        .collect()
}

async fn said<S: Storage + ?Sized>(
    store: &S,
    album: AlbumId,
    work: Option<WorkId>,
    viewer: UserId,
) -> Vec<String> {
    store
        .photo_album_comments(album, work, viewer, 100)
        .await
        .expect("comments")
        .into_iter()
        .map(|c| c.body)
        .collect()
}

/// The feed's likes and comments, as (kind, who, photo).
async fn social_feed<S: Storage + ?Sized>(
    store: &S,
    album: AlbumId,
) -> Vec<(AlbumActivityKind, UserId, Option<WorkId>)> {
    store
        .photo_album_activity(album, 100)
        .await
        .expect("activity")
        .into_iter()
        .filter(|a| {
            matches!(
                a.kind,
                AlbumActivityKind::Liked | AlbumActivityKind::Commented
            )
        })
        .map(|a| (a.kind, a.actor_id, a.work_ids.first().copied()))
        .collect()
}

async fn only_an_albums_people_like_and_comment<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "social-owner", false).await;
    let (contributor, contributor_library) = photographer(store, "social-contributor", false).await;
    let (viewer, _) = photographer(store, "social-viewer", false).await;
    let (admin, _) = photographer(store, "social-admin", true).await;
    let t = now();
    let mine = land(store, owner, library, 1).await;
    let elsewhere = land(store, owner, library, 2).await;
    let theirs = land(store, contributor, contributor_library, 1).await;
    let album = shared_album(
        store,
        owner,
        &[mine],
        &[
            (contributor, AlbumRole::Contributor),
            (viewer, AlbumRole::Viewer),
        ],
        t,
    )
    .await;
    store
        .add_photo_album_items(album, contributor, &[theirs], t)
        .await
        .expect("contribute");

    for (i, user) in [owner, contributor, viewer].into_iter().enumerate() {
        let at = t + Duration::seconds(1 + i as i64);
        store
            .set_photo_album_like(album, None, user, true, at)
            .await
            .expect("like the album");
    }
    store
        .set_photo_album_like(album, None, viewer, true, t + Duration::seconds(9))
        .await
        .expect("liking twice is fine");
    assert_eq!(
        likers(store, album, None, contributor).await,
        vec![owner, contributor, viewer],
        "every one of its people likes it once, longest-standing first"
    );
    for work in [mine, theirs] {
        store
            .set_photo_album_like(album, Some(work), viewer, true, t + Duration::seconds(5))
            .await
            .expect("like a photo");
    }
    assert_eq!(likers(store, album, Some(mine), owner).await, vec![viewer]);

    assert!(matches!(
        store
            .set_photo_album_like(album, None, admin, true, t)
            .await,
        Err(StorageError::NotFound)
    ));
    assert!(
        matches!(
            store
                .set_photo_album_like(album, Some(elsewhere), owner, true, t)
                .await,
            Err(StorageError::NotFound)
        ),
        "a photo the album doesn't hold isn't liked in it"
    );
    assert!(likers(store, album, None, admin).await.is_empty());

    let on_album = store
        .add_photo_album_comment(&comment(
            album,
            None,
            viewer,
            "  Lovely  ",
            t + Duration::seconds(6),
        ))
        .await
        .expect("comment");
    assert_eq!(on_album.body, "Lovely", "trimmed");
    assert_eq!(on_album.album_owner_id, owner);
    assert!(!on_album.former_member);
    let on_photo = store
        .add_photo_album_comment(&comment(
            album,
            Some(mine),
            contributor,
            "Where was this?",
            t + Duration::seconds(7),
        ))
        .await
        .expect("comment on a photo");
    for (body, why) in [
        ("   ", "empty"),
        (&"x".repeat(MAX_COMMENT_CHARS + 1), "too long"),
    ] {
        assert!(
            matches!(
                store
                    .add_photo_album_comment(&comment(album, None, viewer, body, t))
                    .await,
                Err(StorageError::InvalidInput(_))
            ),
            "{why}"
        );
    }
    store
        .add_photo_album_comment(&comment(
            album,
            None,
            viewer,
            &"x".repeat(MAX_COMMENT_CHARS),
            t,
        ))
        .await
        .expect("the longest comment");
    for (author, work) in [(admin, None), (owner, Some(elsewhere))] {
        assert!(matches!(
            store
                .add_photo_album_comment(&comment(album, work, author, "no", t))
                .await,
            Err(StorageError::NotFound)
        ));
    }
    assert_eq!(
        said(store, album, Some(mine), viewer).await,
        vec!["Where was this?"]
    );
    assert_eq!(said(store, album, None, owner).await.len(), 2);
    assert!(said(store, album, None, admin).await.is_empty());
    assert!(said(store, album, Some(mine), admin).await.is_empty());

    let feed = social_feed(store, album).await;
    assert!(feed.contains(&(AlbumActivityKind::Commented, contributor, Some(mine))));
    assert!(feed.contains(&(AlbumActivityKind::Commented, viewer, None)));
    assert!(feed.contains(&(AlbumActivityKind::Liked, viewer, Some(theirs))));
    assert!(feed.contains(&(AlbumActivityKind::Liked, owner, None)));
    let activity = store.photo_album_activity(album, 100).await.expect("feed");
    assert!(
        activity.windows(2).all(|w| w[0].at >= w[1].at),
        "newest first"
    );
    assert_eq!(
        activity
            .iter()
            .find(|a| a.id == on_photo.id.into_uuid())
            .and_then(|a| a.comment.as_ref())
            .map(|c| c.body.as_str()),
        Some("Where was this?")
    );
    assert_eq!(
        store
            .photo_album_activity(album, 2)
            .await
            .expect("feed")
            .len(),
        2,
        "the limit holds across every kind"
    );

    // Its author and the album's owner delete a comment; nobody else.
    assert!(matches!(
        store.delete_photo_album_comment(on_photo.id, viewer).await,
        Err(StorageError::Conflict(_))
    ));
    assert_eq!(
        store
            .delete_photo_album_comment(on_photo.id, admin)
            .await
            .expect("unseen"),
        None
    );
    assert_eq!(
        store
            .delete_photo_album_comment(on_album.id, owner)
            .await
            .expect("owner deletes")
            .map(|c| c.id),
        Some(on_album.id)
    );
    assert_eq!(
        store
            .delete_photo_album_comment(on_photo.id, contributor)
            .await
            .expect("author deletes")
            .map(|c| c.id),
        Some(on_photo.id)
    );
    assert!(
        store
            .delete_photo_album_comment(on_photo.id, contributor)
            .await
            .expect("again")
            .is_none()
    );
    assert!(said(store, album, Some(mine), owner).await.is_empty());
    assert!(
        !social_feed(store, album).await.contains(&(
            AlbumActivityKind::Commented,
            contributor,
            Some(mine)
        )),
        "a deleted comment leaves the feed"
    );

    store
        .set_photo_album_like(album, None, viewer, false, t)
        .await
        .expect("unlike");
    assert_eq!(
        likers(store, album, None, owner).await,
        vec![owner, contributor]
    );
    assert!(
        !social_feed(store, album)
            .await
            .contains(&(AlbumActivityKind::Liked, viewer, None))
    );
    assert!(matches!(
        store
            .set_photo_album_like(album, None, admin, false, t)
            .await,
        Err(StorageError::NotFound)
    ));

    store.delete_photo_album(album).await.expect("delete album");
    for user in [owner, contributor, viewer, admin] {
        store.delete_user(user).await.expect("delete");
    }
}

async fn a_photos_likes_and_comments_follow_the_photo<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "follow-owner", false).await;
    let (member, _) = photographer(store, "follow-member", false).await;
    let t = now();
    let photo = land(store, owner, library, 1).await;
    let album = shared_album(store, owner, &[photo], &[(member, AlbumRole::Viewer)], t).await;
    store
        .set_photo_album_like(album, Some(photo), member, true, t + Duration::seconds(1))
        .await
        .expect("like");
    store
        .add_photo_album_comment(&comment(
            album,
            Some(photo),
            member,
            "Nice",
            t + Duration::seconds(1),
        ))
        .await
        .expect("comment");
    let present = || async move {
        let likes = likers(store, album, Some(photo), owner).await;
        let comments = said(store, album, Some(photo), member).await;
        let feed = social_feed(store, album).await;
        assert_eq!(likes.is_empty(), comments.is_empty());
        assert_eq!(feed.is_empty(), comments.is_empty());
        let unread = store
            .photo_album_unread(album, owner)
            .await
            .expect("unread")
            .expect("theirs");
        // The member's like and comment while shown; they joined as it was made.
        assert_eq!(unread.count, if comments.is_empty() { 0 } else { 2 });
        !comments.is_empty()
    };
    assert!(present().await);

    store
        .remove_photo_album_items(album, owner, &[photo])
        .await
        .expect("take out");
    assert!(!present().await, "out of the album, out of view");
    assert!(matches!(
        store
            .set_photo_album_like(album, Some(photo), member, true, t)
            .await,
        Err(StorageError::NotFound)
    ));
    store
        .add_photo_album_items(album, owner, &[photo], t)
        .await
        .expect("put back");
    assert!(present().await, "back in, back in view");

    store
        .change_photo_assets(owner, &[photo], &PhotoChange::Trash(t))
        .await
        .expect("trash");
    assert!(!present().await, "trashed, out of view");
    assert!(matches!(
        store
            .add_photo_album_comment(&comment(album, Some(photo), member, "Hm", t))
            .await,
        Err(StorageError::NotFound)
    ));
    store
        .change_photo_assets(owner, &[photo], &PhotoChange::Restore)
        .await
        .expect("restore");
    assert!(present().await, "restored, back in view");

    for user in [owner, member] {
        store.delete_user(user).await.expect("delete");
    }
}

async fn a_former_members_comments_stay_and_likes_rest<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "former-owner", false).await;
    let (member, member_library) = photographer(store, "former-member", false).await;
    let t = now();
    let photo = land(store, owner, library, 1).await;
    let theirs = land(store, member, member_library, 1).await;
    let album = shared_album(
        store,
        owner,
        &[photo],
        &[(member, AlbumRole::Contributor)],
        t,
    )
    .await;
    store
        .add_photo_album_items(album, member, &[theirs], t)
        .await
        .expect("contribute");
    store
        .set_photo_album_like(album, None, member, true, t)
        .await
        .expect("like");
    for work in [None, Some(theirs)] {
        store
            .add_photo_album_comment(&comment(album, work, member, "Mine", t))
            .await
            .expect("comment");
    }

    store
        .remove_photo_album_member(album, member, t + Duration::seconds(1))
        .await
        .expect("remove");
    let left = store
        .photo_album_comments(album, None, owner, 100)
        .await
        .expect("comments");
    assert_eq!(left.len(), 1, "their word on the album stays");
    assert!(left[0].former_member, "marked as a former member's");
    assert!(
        said(store, album, Some(theirs), owner).await.is_empty(),
        "their photo left with them, and its comments"
    );
    assert!(
        likers(store, album, None, owner).await.is_empty(),
        "a like counts only from someone in it"
    );
    assert_eq!(
        social_feed(store, album).await,
        vec![(AlbumActivityKind::Commented, member, None)]
    );
    assert!(
        said(store, album, None, member).await.is_empty(),
        "they see none of it"
    );
    assert!(
        store
            .photo_album_unread(album, member)
            .await
            .expect("unread")
            .is_none()
    );
    assert!(matches!(
        store.delete_photo_album_comment(left[0].id, member).await,
        Ok(None)
    ));

    store
        .set_photo_album_member(&AlbumMember {
            album_id: album,
            user_id: member,
            role: AlbumRole::Viewer,
            added_at: t + Duration::seconds(2),
        })
        .await
        .expect("back");
    let back = store
        .photo_album_comments(album, None, member, 100)
        .await
        .expect("comments");
    assert!(!back[0].former_member);
    assert_eq!(likers(store, album, None, owner).await, vec![member]);

    for user in [owner, member] {
        store.delete_user(user).await.expect("delete");
    }
}

async fn unread_is_what_others_did_since_each_last_looked<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "unread-owner", false).await;
    let (member, _) = photographer(store, "unread-member", false).await;
    let (stranger, _) = photographer(store, "unread-stranger", true).await;
    let t = now();
    let first = land(store, owner, library, 1).await;
    let second = land(store, owner, library, 2).await;
    let album = shared_album(store, owner, &[first], &[], t).await;
    store
        .set_photo_album_member(&AlbumMember {
            album_id: album,
            user_id: member,
            role: AlbumRole::Viewer,
            added_at: t + Duration::seconds(1),
        })
        .await
        .expect("member");
    let unread =
        |user: UserId| async move { store.photo_album_unread(album, user).await.expect("unread") };
    let fresh = unread(member).await.expect("theirs");
    assert_eq!(fresh.last_seen_at, None);
    assert_eq!(
        fresh.since,
        t + Duration::seconds(1),
        "new counts from joining"
    );
    assert_eq!(fresh.count, 0, "what came before they joined isn't news");
    assert_eq!(unread(owner).await.map(|u| u.count), Some(1), "they joined");
    assert_eq!(unread(stranger).await, None);

    store
        .add_photo_album_items(album, owner, &[second], t + Duration::seconds(2))
        .await
        .expect("add");
    store
        .add_photo_album_comment(&comment(
            album,
            None,
            owner,
            "Look",
            t + Duration::seconds(3),
        ))
        .await
        .expect("comment");
    store
        .add_photo_album_comment(&comment(
            album,
            None,
            member,
            "Ooh",
            t + Duration::seconds(4),
        ))
        .await
        .expect("comment");
    assert_eq!(
        unread(member).await.map(|u| u.count),
        Some(2),
        "not their own"
    );

    let looked = t + Duration::seconds(5);
    store
        .mark_photo_album_seen(album, member, looked)
        .await
        .expect("seen");
    store
        .mark_photo_album_seen(album, member, t)
        .await
        .expect("an older look changes nothing");
    let seen = unread(member).await.expect("theirs");
    assert_eq!(seen.last_seen_at, Some(looked));
    assert_eq!(seen.since, looked);
    assert_eq!(seen.count, 0);
    assert_eq!(
        unread(owner).await.map(|u| u.count),
        Some(2),
        "each looks for themselves"
    );
    store
        .set_photo_album_like(album, Some(second), owner, true, t + Duration::seconds(6))
        .await
        .expect("like");
    assert_eq!(unread(member).await.map(|u| u.count), Some(1));
    store
        .mark_photo_album_seen(album, stranger, looked)
        .await
        .expect("a stranger's look is nothing");
    assert_eq!(unread(stranger).await, None);

    for user in [owner, member, stranger] {
        store.delete_user(user).await.expect("delete");
    }
}

async fn unread_batch_omits_hidden_albums_and_keeps_each_cutoff<S: Storage + ?Sized>(store: &S) {
    let (owner, _) = photographer(store, "unread-batch-owner", false).await;
    let (viewer, _) = photographer(store, "unread-batch-viewer", true).await;
    let t = now();
    let joined = t + Duration::seconds(1);
    let looked = t + Duration::seconds(2);
    let own = shared_album(store, viewer, &[], &[], t).await;
    let unseen = shared_album(store, owner, &[], &[], t).await;
    let seen = shared_album(store, owner, &[], &[(viewer, AlbumRole::Viewer)], t).await;
    let hidden = shared_album(store, owner, &[], &[], t).await;
    store
        .set_photo_album_member(&AlbumMember {
            album_id: unseen,
            user_id: viewer,
            role: AlbumRole::Viewer,
            added_at: joined,
        })
        .await
        .expect("member");
    store
        .mark_photo_album_seen(seen, viewer, looked)
        .await
        .expect("seen");
    for album in [unseen, seen, hidden] {
        store
            .add_photo_album_comment(&comment(album, None, owner, "Look", looked))
            .await
            .expect("comment");
    }

    let unread = store
        .photo_albums_unread(viewer, &[seen, hidden, unseen, AlbumId::new(), own, seen])
        .await
        .expect("unread batch");
    assert_eq!(unread.len(), 3, "only visible albums, once each");
    for (album, last_seen_at, since, count) in [
        (own, None, t, 0),
        (unseen, None, joined, 1),
        (seen, Some(looked), looked, 0),
    ] {
        let state = unread.get(&album).expect("visible");
        assert_eq!(
            (state.last_seen_at, state.since, state.count),
            (last_seen_at, since, count)
        );
    }

    for user in [owner, viewer] {
        store.delete_user(user).await.expect("delete");
    }
}

async fn an_erased_account_takes_its_likes_and_comments<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "erase-owner", false).await;
    let (member, _) = photographer(store, "erase-member", false).await;
    let (other, _) = photographer(store, "erase-other", false).await;
    let t = now();
    let photo = land(store, owner, library, 1).await;
    let album = shared_album(
        store,
        owner,
        &[photo],
        &[(member, AlbumRole::Viewer), (other, AlbumRole::Viewer)],
        t,
    )
    .await;
    for user in [member, other] {
        for work in [None, Some(photo)] {
            store
                .set_photo_album_like(album, work, user, true, t)
                .await
                .expect("like");
            store
                .add_photo_album_comment(&comment(album, work, user, "Hi", t))
                .await
                .expect("comment");
        }
    }
    // Taken off first, so their comments would stay if the account did.
    store
        .remove_photo_album_member(album, member, t)
        .await
        .expect("remove");
    store
        .delete_account(member, t)
        .await
        .expect("erase")
        .expect("there");
    store.finish_account_purge(member).await.expect("finish");
    for work in [None, Some(photo)] {
        let comments = store
            .photo_album_comments(album, work, owner, 100)
            .await
            .expect("comments");
        assert_eq!(
            comments.iter().map(|c| c.author_id).collect::<Vec<_>>(),
            vec![other]
        );
        assert_eq!(likers(store, album, work, owner).await, vec![other]);
    }
    assert!(
        social_feed(store, album)
            .await
            .iter()
            .all(|(_, who, _)| *who == other)
    );

    for user in [owner, other] {
        store.delete_user(user).await.expect("delete");
    }
}

async fn a_link_shows_comments_only_when_its_owner_says<S: Storage + ?Sized>(store: &S) {
    let (owner, library) = photographer(store, "link-owner", false).await;
    let (member, _) = photographer(store, "link-member", false).await;
    let t = now();
    let shown = land(store, owner, library, 1).await;
    let trashed = land(store, owner, library, 2).await;
    let album = shared_album(
        store,
        owner,
        &[shown, trashed],
        &[(member, AlbumRole::Viewer)],
        t,
    )
    .await;
    for (work, body) in [
        (None, "On the album"),
        (Some(shown), "On a photo"),
        (Some(trashed), "On the trashed one"),
    ] {
        store
            .add_photo_album_comment(&comment(album, work, member, body, t))
            .await
            .expect("comment");
    }
    store
        .change_photo_assets(owner, &[trashed], &PhotoChange::Trash(t))
        .await
        .expect("trash");
    let link = ShareLink {
        id: ShareLinkId::new(),
        owner_id: owner,
        album_id: Some(album),
        title: None,
        created_at: t,
        expires_at: None,
        password_hash: None,
        allow_download: false,
        item_count: 0,
    };
    store.create_share_link(&link, &[]).await.expect("link");
    let shown_by = |link: ShareLinkId| async move {
        store
            .share_link_comments(link, 100)
            .await
            .expect("link comments")
            .into_iter()
            .map(|c| c.body)
            .collect::<Vec<_>>()
    };
    assert!(
        !store
            .share_link_shows_comments(link.id)
            .await
            .expect("shows")
    );
    assert!(shown_by(link.id).await.is_empty(), "off unless asked");
    store
        .set_share_link_comments(link.id, true)
        .await
        .expect("on");
    assert!(
        store
            .share_link_shows_comments(link.id)
            .await
            .expect("shows")
    );
    assert_eq!(
        shown_by(link.id).await,
        vec!["On the album", "On a photo"],
        "only what the link shows"
    );
    store
        .set_share_link_comments(link.id, false)
        .await
        .expect("off");
    assert!(shown_by(link.id).await.is_empty());

    let photos = ShareLink {
        id: ShareLinkId::new(),
        album_id: None,
        ..link.clone()
    };
    store
        .create_share_link(&photos, &[shown])
        .await
        .expect("photos link");
    assert!(matches!(
        store.set_share_link_comments(photos.id, true).await,
        Err(StorageError::InvalidInput(_))
    ));
    assert!(matches!(
        store
            .set_share_link_comments(ShareLinkId::new(), true)
            .await,
        Err(StorageError::NotFound)
    ));

    for user in [owner, member] {
        store.delete_user(user).await.expect("delete");
    }
}
