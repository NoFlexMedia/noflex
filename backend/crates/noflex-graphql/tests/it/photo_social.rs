// SPDX-License-Identifier: AGPL-3.0-only

//! Likes and comments in shared albums through the API: only an album's
//! people reach them, whoever else asks (an administrator too) finds no
//! album, and its activity is pushed as it happens.

use std::{sync::Arc, time::Duration};

use async_graphql::Request;
use futures::StreamExt as _;
use noflex_auth::{JwtConfig, Principal};
use noflex_core::{LibraryId, WorkId};
use noflex_graphql::{NoflexSchema, SchemaContext, build_schema};
use noflex_storage::{RequestUser, Storage, domain::User};
use noflex_storage_turso::TursoStore;
use serde_json::{Value, json};
use time::macros::datetime;

use crate::photos::{land, run, user};

struct World {
    schema: NoflexSchema,
    owner: User,
    contributor: User,
    viewer: User,
    admin: User,
    photo: WorkId,
    album: String,
}

async fn library_of(schema: &NoflexSchema, user: &User) -> LibraryId {
    let made = run(
        schema,
        user,
        r#"mutation { createPhotoLibrary(name: "Mine") { libraryId } }"#,
    )
    .await
    .expect("library");
    LibraryId::from_uuid(
        uuid::Uuid::parse_str(made["createPhotoLibrary"]["libraryId"].as_str().unwrap()).unwrap(),
    )
}

/// An owner's album of one photo, shared with a contributor and a viewer;
/// an administrator who isn't in it.
async fn world() -> World {
    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    let (owner, contributor, viewer, admin) = (
        user("owner", false),
        user("contrib", false),
        user("viewer", false),
        user("boss", true),
    );
    for user in [&owner, &contributor, &viewer, &admin] {
        store.upsert_user(user).await.expect("user");
    }
    let store: Arc<dyn Storage> = Arc::new(store);
    store
        .set_photo_policy(&noflex_storage::PhotoPolicy {
            can_create_library: true,
            ..noflex_storage::PhotoPolicy::default_for(owner.id)
        })
        .await
        .expect("policy");
    let mut context = SchemaContext::new(store.clone());
    context.jwt = Some(Arc::new(
        JwtConfig::dev(b"photo-social-graphql-tests-32-bytes!").expect("jwt"),
    ));
    let schema = build_schema(context);
    let library = library_of(&schema, &owner).await;
    let photo = land(store.as_ref(), library, 1, datetime!(2026-05-01 10:00 UTC)).await;
    let made = run(
        &schema,
        &owner,
        format!(
            r#"mutation {{ createPhotoAlbum(input: {{ title: "Trip", workIds: ["{photo}"] }}) {{ id }} }}"#
        ),
    )
    .await
    .expect("album");
    let album = made["createPhotoAlbum"]["id"].as_str().unwrap().to_string();
    for (name, role) in [("contrib", "CONTRIBUTOR"), ("viewer", "VIEWER")] {
        run(
            &schema,
            &owner,
            format!(
                r#"mutation {{ addPhotoAlbumMember(id: "{album}", username: "{name}", role: {role}) {{ userId }} }}"#
            ),
        )
        .await
        .expect("member");
    }
    World {
        schema,
        owner,
        contributor,
        viewer,
        admin,
        photo,
        album,
    }
}

async fn like(w: &World, who: &User, work: Option<WorkId>, liked: bool) -> Result<Value, String> {
    let work = work.map_or("null".to_string(), |w| format!("\"{w}\""));
    run(
        &w.schema,
        who,
        format!(
            r#"mutation {{ setPhotoAlbumLike(id: "{}", workId: {work}, liked: {liked}) {{ count liked people {{ name }} }} }}"#,
            w.album
        ),
    )
    .await
    .map(|v| v["setPhotoAlbumLike"].clone())
}

async fn comment(
    w: &World,
    who: &User,
    work: Option<WorkId>,
    body: &str,
) -> Result<String, String> {
    let work = work.map_or("null".to_string(), |w| format!("\"{w}\""));
    run(
        &w.schema,
        who,
        format!(
            r#"mutation {{ commentOnPhotoAlbum(id: "{}", workId: {work}, body: {}) {{ id }} }}"#,
            w.album,
            serde_json::to_string(body).unwrap()
        ),
    )
    .await
    .map(|v| v["commentOnPhotoAlbum"]["id"].as_str().unwrap().to_string())
}

/// The album as `who` reads it, with its likes and comments, the photo's too.
async fn album(w: &World, who: &User) -> Value {
    run(
        &w.schema,
        who,
        format!(
            r#"{{ photoAlbum(id: "{album}") {{
                likes {{ count liked people {{ name }} }}
                photoLikes: likes(workId: "{photo}") {{ count }}
                comments {{ body author {{ name }} formerMember canDelete mine }}
                photoComments: comments(workId: "{photo}") {{ body }}
                unread {{ count }}
                activity {{ kind actor {{ name }} comment {{ body }} }}
            }} }}"#,
            album = w.album,
            photo = w.photo
        ),
    )
    .await
    .expect("album")["photoAlbum"]
        .clone()
}

async fn delete_comment(w: &World, who: &User, id: &str) -> Result<Value, String> {
    run(
        &w.schema,
        who,
        format!(r#"mutation {{ deletePhotoAlbumComment(id: "{id}") {{ body }} }}"#),
    )
    .await
}

/// The stream's next frame, or `None` once it ends; it must come in time.
async fn next<S>(stream: &mut S) -> Option<async_graphql::Response>
where
    S: futures::Stream<Item = async_graphql::Response> + Unpin,
{
    tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .expect("in time")
}

fn as_user(query: &str, who: &User) -> Request {
    Request::new(query)
        .data(Principal {
            user_id: who.id,
            is_admin: who.is_admin,
            session_id: None,
        })
        .data(RequestUser {
            user_id: who.id,
            is_admin: who.is_admin,
        })
}

#[tokio::test]
async fn an_albums_people_like_and_comment_and_nobody_else_reaches_it() {
    let w = world().await;
    for who in [&w.owner, &w.contributor, &w.viewer] {
        like(&w, who, None, true).await.expect("like");
    }
    let liked = like(&w, &w.viewer, Some(w.photo), true)
        .await
        .expect("like a photo");
    assert_eq!(
        liked,
        json!({ "count": 1, "liked": true, "people": [{ "name": "viewer" }] })
    );
    comment(&w, &w.viewer, None, "Lovely")
        .await
        .expect("comment");
    let on_photo = comment(&w, &w.contributor, Some(w.photo), "Where was this?")
        .await
        .expect("comment on the photo");
    assert_eq!(
        comment(&w, &w.viewer, None, &"x".repeat(2001)).await,
        Err("a comment is 1 to 2000 characters".into())
    );

    let seen = album(&w, &w.owner).await;
    assert_eq!(seen["likes"]["count"], 3);
    assert_eq!(seen["likes"]["liked"], true);
    assert_eq!(seen["photoLikes"]["count"], 1);
    assert_eq!(
        seen["comments"],
        json!([{ "body": "Lovely", "author": { "name": "viewer" }, "formerMember": false, "canDelete": true, "mine": false }])
    );
    assert_eq!(
        seen["photoComments"],
        json!([{ "body": "Where was this?" }])
    );
    let kinds: Vec<&str> = seen["activity"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["kind"].as_str().unwrap())
        .collect();
    for kind in ["ADDED", "JOINED", "LIKED", "COMMENTED"] {
        assert!(kinds.contains(&kind), "{kind} in {kinds:?}");
    }
    assert!(
        seen["activity"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["comment"]["body"] == "Where was this?")
    );
    let theirs = album(&w, &w.contributor).await;
    assert_eq!(
        theirs["comments"][0]["canDelete"], false,
        "a member deletes only their own"
    );

    // An administrator who isn't in it finds nothing to read or write.
    assert_eq!(album(&w, &w.admin).await, Value::Null);
    assert_eq!(
        like(&w, &w.admin, None, true).await,
        Err("album not found".into())
    );
    assert_eq!(
        comment(&w, &w.admin, None, "Hi").await,
        Err("album not found".into())
    );
    let activity = run(
        &w.schema,
        &w.admin,
        format!(r#"{{ photoAlbumActivity(id: "{}") {{ kind }} }}"#, w.album),
    )
    .await
    .expect("activity");
    assert_eq!(activity["photoAlbumActivity"], json!([]));
    let deleted = run(
        &w.schema,
        &w.admin,
        format!(r#"mutation {{ deletePhotoAlbumComment(id: "{on_photo}") {{ id }} }}"#),
    )
    .await
    .expect("delete");
    assert_eq!(deleted["deletePhotoAlbumComment"], Value::Null);

    // Its author and the album's owner delete a comment; another member can't.
    assert_eq!(
        delete_comment(&w, &w.viewer, &on_photo).await,
        Err("only its author or the album's owner can delete a comment".into())
    );
    assert_eq!(
        delete_comment(&w, &w.owner, &on_photo)
            .await
            .expect("owner deletes")["deletePhotoAlbumComment"]["body"],
        "Where was this?"
    );
    assert_eq!(album(&w, &w.owner).await["photoComments"], json!([]));

    like(&w, &w.viewer, None, false).await.expect("unlike");
    assert_eq!(album(&w, &w.owner).await["likes"]["count"], 2);
}

#[tokio::test]
async fn a_removed_member_reads_nothing_and_their_comments_stay_marked() {
    let w = world().await;
    like(&w, &w.viewer, None, true).await.expect("like");
    comment(&w, &w.viewer, None, "Bye").await.expect("comment");
    run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ removePhotoAlbumMember(id: "{}", userId: "{}") {{ userId }} }}"#,
            w.album, w.viewer.id
        ),
    )
    .await
    .expect("remove");
    let seen = album(&w, &w.owner).await;
    assert_eq!(
        seen["comments"],
        json!([{ "body": "Bye", "author": { "name": "viewer" }, "formerMember": true, "canDelete": true, "mine": false }])
    );
    assert_eq!(seen["likes"]["count"], 0);
    assert_eq!(album(&w, &w.viewer).await, Value::Null);
    assert_eq!(
        comment(&w, &w.viewer, None, "Again").await,
        Err("album not found".into())
    );
}

#[tokio::test]
async fn a_trashed_photo_takes_its_comments_until_restored() {
    let w = world().await;
    comment(&w, &w.viewer, Some(w.photo), "Nice")
        .await
        .expect("comment");
    like(&w, &w.viewer, Some(w.photo), true)
        .await
        .expect("like");
    let photo = w.photo;
    let change = |verb: &str| {
        run(
            &w.schema,
            &w.owner,
            format!(r#"mutation {{ {verb}(workIds: ["{photo}"]) {{ workId }} }}"#),
        )
    };
    change("trashPhotos").await.expect("trash");
    let seen = album(&w, &w.viewer).await;
    assert_eq!(seen["photoComments"], json!([]));
    assert_eq!(seen["photoLikes"]["count"], 0);
    assert_eq!(
        comment(&w, &w.viewer, Some(w.photo), "Gone?").await,
        Err("that photo isn't in the album".into())
    );
    change("restorePhotos").await.expect("restore");
    let seen = album(&w, &w.viewer).await;
    assert_eq!(seen["photoComments"], json!([{ "body": "Nice" }]));
    assert_eq!(seen["photoLikes"]["count"], 1);
}

#[tokio::test]
async fn whats_new_shows_on_the_album_list_until_looked_at() {
    let w = world().await;
    let unread = |who: &User| {
        let schema = &w.schema;
        let who = who.clone();
        async move {
            run(
                schema,
                &who,
                "{ photoAlbums { unread { count lastSeenAt } } }",
            )
            .await
            .expect("albums")["photoAlbums"][0]["unread"]
                .clone()
        }
    };
    assert_eq!(
        unread(&w.viewer).await,
        json!({ "count": 0, "lastSeenAt": null })
    );
    comment(&w, &w.owner, None, "Look").await.expect("comment");
    like(&w, &w.contributor, None, true).await.expect("like");
    assert_eq!(unread(&w.viewer).await["count"], 2);
    run(
        &w.schema,
        &w.viewer,
        format!(
            r#"mutation {{ markPhotoAlbumSeen(id: "{}") {{ unread {{ count }} }} }}"#,
            w.album
        ),
    )
    .await
    .expect("seen");
    let after = unread(&w.viewer).await;
    assert_eq!(after["count"], 0);
    assert!(after["lastSeenAt"].is_string());
    assert!(
        run(
            &w.schema,
            &w.admin,
            format!(
                r#"mutation {{ markPhotoAlbumSeen(id: "{}") {{ id }} }}"#,
                w.album
            ),
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn album_activity_is_pushed_until_the_reader_is_taken_off() {
    let w = world().await;
    let query = format!(
        r#"subscription {{ photoAlbumActivity(id: "{}") {{ kind comment {{ body }} }} }}"#,
        w.album
    );
    let mut stream = w.schema.execute_stream(as_user(&query, &w.viewer));
    let first = next(&mut stream).await.expect("a frame");
    assert!(first.errors.is_empty(), "{:?}", first.errors);
    comment(&w, &w.owner, None, "Hello").await.expect("comment");
    let pushed = next(&mut stream).await.expect("a frame");
    let data = pushed.data.into_json().expect("json");
    assert_eq!(data["photoAlbumActivity"][0]["comment"]["body"], "Hello");

    run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ removePhotoAlbumMember(id: "{}", userId: "{}") {{ userId }} }}"#,
            w.album, w.viewer.id
        ),
    )
    .await
    .expect("remove");
    assert!(
        next(&mut stream).await.is_none(),
        "the stream ends once they're out"
    );

    let mut refused = w.schema.execute_stream(as_user(&query, &w.admin));
    assert!(
        next(&mut refused).await.is_none(),
        "nothing for someone not in it"
    );
}

#[tokio::test]
async fn a_public_link_shows_comments_only_when_its_owner_turns_them_on() {
    let w = world().await;
    comment(&w, &w.viewer, None, "Lovely")
        .await
        .expect("comment");
    comment(&w, &w.viewer, Some(w.photo), "That light")
        .await
        .expect("comment");
    let made = run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ createPhotoShareLink(input: {{ albumId: "{}" }}) {{ id token showComments }} }}"#,
            w.album
        ),
    )
    .await
    .expect("link");
    let link = &made["createPhotoShareLink"];
    assert_eq!(link["showComments"], false);
    let (id, token) = (
        link["id"].as_str().unwrap(),
        link["token"].as_str().unwrap(),
    );
    let public = || async {
        let response = w
            .schema
            .execute(Request::new(format!(
                r#"{{ publicPhotoShare(token: "{token}") {{ comments {{ authorName body photoId }} }} }}"#
            )))
            .await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        response.data.into_json().unwrap()["publicPhotoShare"]["comments"].clone()
    };
    assert_eq!(public().await, json!([]), "off by default");

    let set = |who: &User, show: bool| {
        let schema = &w.schema;
        let who = who.clone();
        let query = format!(
            r#"mutation {{ setPhotoShareLinkComments(id: "{id}", show: {show}) {{ showComments }} }}"#
        );
        async move { run(schema, &who, query).await }
    };
    assert_eq!(set(&w.viewer, true).await, Err("link not found".into()));
    set(&w.owner, true).await.expect("on");
    assert_eq!(
        public().await,
        json!([
            { "authorName": "viewer", "body": "Lovely", "photoId": null },
            { "authorName": "viewer", "body": "That light", "photoId": w.photo.to_string() },
        ])
    );
    set(&w.owner, false).await.expect("off");
    assert_eq!(public().await, json!([]));
}
