// SPDX-License-Identifier: AGPL-3.0-only

//! Organizing and sharing photos through the API: who may change, add,
//! see and open what.

use std::sync::Arc;

use async_graphql::Request;
use noflex_auth::JwtConfig;
use noflex_core::LibraryId;
use noflex_graphql::{NoflexSchema, SchemaContext, build_schema};
use noflex_storage::{Derivation, Storage, domain::User};
use noflex_storage_turso::TursoStore;
use serde_json::{Value, json};
use time::macros::datetime;

use crate::photos::{land, land_in_burst, run, user};

struct World {
    schema: NoflexSchema,
    store: Arc<dyn Storage>,
    owner: User,
    friend: User,
    admin: User,
    library: LibraryId,
    friend_library: LibraryId,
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

async fn world() -> World {
    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    let (owner, friend, admin) = (
        user("owner", false),
        user("friend", false),
        user("boss", true),
    );
    for user in [&owner, &friend, &admin] {
        store.upsert_user(user).await.expect("user");
    }
    let store: Arc<dyn Storage> = Arc::new(store);
    for user in [&owner, &friend] {
        store
            .set_photo_policy(&noflex_storage::PhotoPolicy {
                can_create_library: true,
                ..noflex_storage::PhotoPolicy::default_for(user.id)
            })
            .await
            .expect("policy");
    }
    let mut context = SchemaContext::new(store.clone());
    context.jwt = Some(Arc::new(
        JwtConfig::dev(b"photo-sharing-graphql-tests-32-bytes").expect("jwt"),
    ));
    let schema = build_schema(context);
    let library = library_of(&schema, &owner).await;
    let friend_library = library_of(&schema, &friend).await;
    World {
        schema,
        store,
        owner,
        friend,
        admin,
        library,
        friend_library,
    }
}

fn ids(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("a list")
        .iter()
        .map(|v| {
            v.get("workId")
                .or_else(|| v.get("id"))
                .unwrap_or(v)
                .as_str()
                .expect("an id")
                .to_string()
        })
        .collect()
}

/// Every photo `scope` shows `user`, newest first.
async fn scope(world: &World, user: &User, scope: &str) -> Vec<String> {
    let months = run(
        &world.schema,
        user,
        format!("{{ photoTimeline(scope: {scope}) {{ month }} }}"),
    )
    .await
    .expect("timeline");
    let mut out = Vec::new();
    for month in months["photoTimeline"].as_array().unwrap() {
        let assets = run(
            &world.schema,
            user,
            format!(
                "{{ photoMonth(month: \"{}\", scope: {scope}) {{ workId }} }}",
                month["month"].as_str().unwrap()
            ),
        )
        .await
        .expect("month");
        out.extend(ids(&assets["photoMonth"]));
    }
    out
}

async fn anonymous(schema: &NoflexSchema, query: impl Into<String>) -> async_graphql::Response {
    schema.execute(Request::new(query)).await
}

fn code(response: &async_graphql::Response) -> Option<String> {
    let error = response.errors.first()?;
    let extensions = serde_json::to_value(&error.extensions).ok()?;
    extensions["code"].as_str().map(str::to_string)
}

#[tokio::test]
async fn an_owner_organizes_their_own_photos_only() {
    let w = world().await;
    let a = land(
        w.store.as_ref(),
        w.library,
        1,
        datetime!(2026-03-01 10:00 UTC),
    )
    .await;
    let b = land(
        w.store.as_ref(),
        w.library,
        2,
        datetime!(2026-03-02 10:00 UTC),
    )
    .await;
    let theirs = land(
        w.store.as_ref(),
        w.friend_library,
        1,
        datetime!(2026-03-03 10:00 UTC),
    )
    .await;

    let favored = run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ setPhotosFavorite(workIds: ["{a}", "{theirs}"], favorite: true) {{ workId favorite }} }}"#
        ),
    )
    .await
    .expect("favorite");
    assert_eq!(
        favored["setPhotosFavorite"],
        json!([{ "workId": a.to_string(), "favorite": true }]),
        "only the caller's photos change"
    );
    run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ setPhotosArchived(workIds: ["{b}"], archived: true) {{ workId }} }}"#
        ),
    )
    .await
    .expect("archive");
    assert_eq!(
        scope(&w, &w.owner, "{ view: TIMELINE }").await,
        vec![a.to_string()]
    );
    assert_eq!(
        scope(&w, &w.owner, "{ view: FAVORITES }").await,
        vec![a.to_string()]
    );
    assert_eq!(
        scope(&w, &w.owner, "{ view: ARCHIVE }").await,
        vec![b.to_string()]
    );

    let edited = run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ editPhotos(workIds: ["{a}"], input: {{ takenAt: "2025-12-31T23:30:00+02:00", location: {{ latitude: 1.5, longitude: 2.5 }} }}) {{ takenAt takenOffsetMinutes takenMonth location {{ latitude }} }} }}"#
        ),
    )
    .await
    .expect("edit");
    assert_eq!(
        edited["editPhotos"][0],
        json!({
            "takenAt": "2025-12-31T21:30:00Z",
            "takenOffsetMinutes": 120,
            "takenMonth": "2025-12",
            "location": { "latitude": 1.5 },
        })
    );
    let both = run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ editPhotos(workIds: ["{a}"], input: {{ shiftMinutes: 60, takenAt: "2025-01-01T00:00:00Z" }}) {{ workId }} }}"#
        ),
    )
    .await;
    assert!(both.is_err(), "a moment or a shift, not both");

    run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ trashPhotos(workIds: ["{a}", "{b}"]) {{ trashedAt }} }}"#),
    )
    .await
    .expect("trash");
    assert_eq!(scope(&w, &w.owner, "{ view: TRASH }").await.len(), 2);
    assert!(scope(&w, &w.owner, "{ view: TIMELINE }").await.is_empty());
    run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ restorePhotos(workIds: ["{b}"]) {{ workId }} }}"#),
    )
    .await
    .expect("restore");
    assert_eq!(
        scope(&w, &w.owner, "{ view: ARCHIVE }").await,
        vec![b.to_string()]
    );
    let deleted = run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ deletePhotos(workIds: ["{a}", "{b}"]) }}"#),
    )
    .await
    .expect("delete");
    assert_eq!(
        deleted["deletePhotos"],
        json!([a.to_string()]),
        "only what's in the trash is deleted"
    );
    let emptied = run(&w.schema, &w.owner, "mutation { emptyPhotoTrash }")
        .await
        .expect("empty");
    assert_eq!(emptied["emptyPhotoTrash"], json!([]));
    assert!(w.store.get_photo_asset(a).await.expect("gone").is_none());
}

#[tokio::test]
async fn album_members_see_it_and_contribute_by_role() {
    let w = world().await;
    let shared = land(
        w.store.as_ref(),
        w.library,
        1,
        datetime!(2026-04-01 10:00 UTC),
    )
    .await;
    let private = land(
        w.store.as_ref(),
        w.library,
        2,
        datetime!(2026-04-02 10:00 UTC),
    )
    .await;
    let friends = land(
        w.store.as_ref(),
        w.friend_library,
        1,
        datetime!(2026-04-03 10:00 UTC),
    )
    .await;
    let made = run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ createPhotoAlbum(input: {{ title: " Spring ", workIds: ["{shared}"] }}) {{ id title itemCount access }} }}"#
        ),
    )
    .await
    .expect("album");
    let album = made["createPhotoAlbum"]["id"].as_str().unwrap().to_string();
    assert_eq!(made["createPhotoAlbum"]["title"], "Spring");
    assert_eq!(made["createPhotoAlbum"]["itemCount"], 1);
    assert_eq!(made["createPhotoAlbum"]["access"], "OWNER");

    let nobody = run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ addPhotoAlbumMember(id: "{album}", username: "nobody", role: VIEWER) {{ userId }} }}"#),
    )
    .await;
    assert_eq!(
        nobody.unwrap_err(),
        "nobody on this server goes by that username"
    );
    let not_theirs = run(
        &w.schema,
        &w.friend,
        format!(r#"mutation {{ addPhotoAlbumMember(id: "{album}", username: "boss", role: VIEWER) {{ userId }} }}"#),
    )
    .await;
    assert_eq!(not_theirs.unwrap_err(), "album not found");
    let member = run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ addPhotoAlbumMember(id: "{album}", username: "friend", role: VIEWER) {{ role name }} }}"#),
    )
    .await
    .expect("member");
    assert_eq!(
        member["addPhotoAlbumMember"],
        json!({ "role": "VIEWER", "name": "friend" })
    );

    let seen = run(
        &w.schema,
        &w.friend,
        format!(r#"{{ photoAlbum(id: "{album}") {{ access owner {{ name }} cover {{ workId }} members {{ name }} }} photoAlbums {{ id }} }}"#),
    )
    .await
    .expect("seen");
    assert_eq!(seen["photoAlbum"]["access"], "VIEWER");
    assert_eq!(seen["photoAlbum"]["owner"]["name"], "owner");
    assert_eq!(seen["photoAlbum"]["cover"]["workId"], shared.to_string());
    assert_eq!(seen["photoAlbums"], json!([{ "id": album }]));
    assert_eq!(
        scope(&w, &w.friend, &format!(r#"{{ album: "{album}" }}"#)).await,
        vec![shared.to_string()]
    );
    let asset = run(
        &w.schema,
        &w.friend,
        format!(r#"{{ a: photoAsset(workId: "{shared}") {{ workId owner {{ name }} }} b: photoAsset(workId: "{private}") {{ workId }} }}"#),
    )
    .await
    .expect("assets");
    assert_eq!(asset["a"]["owner"]["name"], "owner");
    assert_eq!(asset["b"], Value::Null, "never the rest of the library");
    let viewer_adds = run(
        &w.schema,
        &w.friend,
        format!(r#"mutation {{ addToPhotoAlbum(id: "{album}", workIds: ["{friends}"]) {{ itemCount }} }}"#),
    )
    .await;
    assert_eq!(
        viewer_adds.unwrap_err(),
        "you can see this album but not add to it"
    );
    let admin_sees = run(
        &w.schema,
        &w.admin,
        format!(r#"{{ photoAlbum(id: "{album}") {{ id }} photoAsset(workId: "{shared}") {{ workId }} }}"#),
    )
    .await
    .expect("admin");
    assert_eq!(
        admin_sees,
        json!({ "photoAlbum": null, "photoAsset": null }),
        "an administrator who isn't a member sees nothing"
    );
    assert!(
        scope(&w, &w.admin, &format!(r#"{{ album: "{album}" }}"#))
            .await
            .is_empty()
    );

    // As a contributor, the friend adds their own photo, not the owner's.
    let friend_id = w.friend.id;
    run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ setPhotoAlbumMemberRole(id: "{album}", userId: "{friend_id}", role: CONTRIBUTOR) {{ role }} }}"#),
    )
    .await
    .expect("role");
    let added = run(
        &w.schema,
        &w.friend,
        format!(r#"mutation {{ addToPhotoAlbum(id: "{album}", workIds: ["{friends}", "{private}"]) {{ itemCount }} }}"#),
    )
    .await
    .expect("contribute");
    assert_eq!(added["addToPhotoAlbum"]["itemCount"], 2);
    let owner_sees = run(
        &w.schema,
        &w.owner,
        format!(r#"{{ photoAsset(workId: "{friends}") {{ owner {{ name }} }} photoAlbum(id: "{album}") {{ activity {{ kind actor {{ name }} itemCount items {{ workId }} }} }} }}"#),
    )
    .await
    .expect("owner sees");
    assert_eq!(owner_sees["photoAsset"]["owner"]["name"], "friend");
    let activity = owner_sees["photoAlbum"]["activity"].as_array().unwrap();
    assert_eq!(
        activity[0],
        json!({
            "kind": "ADDED",
            "actor": { "name": "friend" },
            "itemCount": 1,
            "items": [{ "workId": friends.to_string() }],
        }),
        "the album says who added what"
    );
    assert!(activity.iter().any(|a| a["kind"] == "JOINED"));

    // Leaving takes the album and what they added with them.
    let left = run(
        &w.schema,
        &w.friend,
        format!(r#"mutation {{ removePhotoAlbumMember(id: "{album}", userId: "{friend_id}") {{ role }} }}"#),
    )
    .await
    .expect("leave");
    assert_eq!(left["removePhotoAlbumMember"]["role"], "CONTRIBUTOR");
    let gone = run(
        &w.schema,
        &w.friend,
        format!(r#"{{ photoAlbum(id: "{album}") {{ id }} photoAsset(workId: "{shared}") {{ workId }} }}"#),
    )
    .await
    .expect("gone");
    assert_eq!(gone, json!({ "photoAlbum": null, "photoAsset": null }));
    let owner_after = run(
        &w.schema,
        &w.owner,
        format!(r#"{{ photoAsset(workId: "{friends}") {{ workId }} }}"#),
    )
    .await
    .expect("after");
    assert_eq!(owner_after["photoAsset"], Value::Null);
}

#[tokio::test]
async fn an_owner_adds_someone_from_the_directory_only_when_allowed() {
    let w = world().await;
    let made = run(
        &w.schema,
        &w.owner,
        r#"mutation { createPhotoAlbum(input: { title: "Trip" }) { id } }"#,
    )
    .await
    .expect("album");
    let album = made["createPhotoAlbum"]["id"].as_str().unwrap().to_string();
    let add = |id: String| {
        format!(
            r#"mutation {{ addPhotoAlbumMember(id: "{album}", userId: "{id}", role: VIEWER) {{ name }} }}"#
        )
    };

    // Without the directory, an id is no way in, real or not.
    let refused = run(&w.schema, &w.owner, add(w.friend.id.to_string())).await;
    assert_eq!(refused.unwrap_err(), "enter their username");

    w.store
        .set_user_browses_people(w.owner.id, true)
        .await
        .expect("grant");
    let unknown = run(
        &w.schema,
        &w.owner,
        add(noflex_core::UserId::new().to_string()),
    )
    .await;
    assert_eq!(unknown.unwrap_err(), "enter their username");
    let added = run(&w.schema, &w.owner, add(w.friend.id.to_string()))
        .await
        .expect("member");
    assert_eq!(added["addPhotoAlbumMember"], json!({ "name": "friend" }));

    let both = run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ addPhotoAlbumMember(id: "{album}", username: "boss", userId: "{}", role: VIEWER) {{ name }} }}"#,
            w.admin.id
        ),
    )
    .await;
    assert_eq!(
        both.unwrap_err(),
        "name one person: a username or someone from the list"
    );
}

#[tokio::test]
async fn a_partner_sees_the_library_from_the_date_and_merges_it() {
    let w = world().await;
    let old = land(
        w.store.as_ref(),
        w.library,
        1,
        datetime!(2020-01-01 10:00 UTC),
    )
    .await;
    let new = land(
        w.store.as_ref(),
        w.library,
        2,
        datetime!(2025-01-01 10:00 UTC),
    )
    .await;
    let mine = land(
        w.store.as_ref(),
        w.friend_library,
        1,
        datetime!(2025-06-01 10:00 UTC),
    )
    .await;
    let share = run(
        &w.schema,
        &w.owner,
        r#"mutation { sharePhotoLibrary(username: "friend", since: "2024-01-01T00:00:00Z") { partner { name } since inTimeline } }"#,
    )
    .await
    .expect("share");
    assert_eq!(
        share["sharePhotoLibrary"],
        json!({ "partner": { "name": "friend" }, "since": "2024-01-01T00:00:00Z", "inTimeline": false })
    );
    let owner_id = w.owner.id;
    let partners = run(
        &w.schema,
        &w.friend,
        "{ photoPartners { outgoing { ownerId } incoming { owner { name } } } }",
    )
    .await
    .expect("partners");
    assert_eq!(
        partners["photoPartners"],
        json!({ "outgoing": null, "incoming": [{ "owner": { "name": "owner" } }] })
    );
    assert_eq!(
        scope(&w, &w.friend, &format!(r#"{{ partner: "{owner_id}" }}"#)).await,
        vec![new.to_string()]
    );
    let old_seen = run(
        &w.schema,
        &w.friend,
        format!(r#"{{ photoAsset(workId: "{old}") {{ workId }} }}"#),
    )
    .await
    .expect("old");
    assert_eq!(
        old_seen["photoAsset"],
        Value::Null,
        "nothing from before the date"
    );
    assert_eq!(
        scope(&w, &w.friend, "{ view: TIMELINE }").await,
        vec![mine.to_string()]
    );
    run(
        &w.schema,
        &w.friend,
        format!(r#"mutation {{ setPartnerShareInTimeline(ownerId: "{owner_id}", inTimeline: true) {{ inTimeline }} }}"#),
    )
    .await
    .expect("merge");
    let month = run(
        &w.schema,
        &w.friend,
        r#"{ photoMonth(month: "2025-01") { workId ownerId owner { name } } }"#,
    )
    .await
    .expect("merged");
    assert_eq!(
        month["photoMonth"],
        json!([{ "workId": new.to_string(), "ownerId": owner_id.to_string(), "owner": { "name": "owner" } }]),
        "merged photos say whose they are"
    );
    let changed = run(
        &w.schema,
        &w.friend,
        format!(r#"mutation {{ trashPhotos(workIds: ["{new}"]) {{ workId }} }}"#),
    )
    .await
    .expect("trash theirs");
    assert_eq!(
        changed["trashPhotos"],
        json!([]),
        "a partner can't change them"
    );
    run(
        &w.schema,
        &w.owner,
        "mutation { stopSharingPhotoLibrary { partnerId } }",
    )
    .await
    .expect("stop");
    assert_eq!(
        scope(&w, &w.friend, "{ view: TIMELINE }").await,
        vec![mine.to_string()]
    );
}

#[tokio::test]
async fn a_public_link_opens_only_its_photos_and_only_with_its_password() {
    let w = world().await;
    let shown = land(
        w.store.as_ref(),
        w.library,
        1,
        datetime!(2026-06-01 10:00 UTC),
    )
    .await;
    let hidden = land(
        w.store.as_ref(),
        w.library,
        2,
        datetime!(2026-06-02 10:00 UTC),
    )
    .await;
    let theirs = land(
        w.store.as_ref(),
        w.friend_library,
        1,
        datetime!(2026-06-03 10:00 UTC),
    )
    .await;
    w.store
        .record_photo_derivation(
            shown,
            noflex_storage::SealedUnder::Plain,
            &Derivation::Made {
                thumbhash: vec![1, 2, 3],
                derivatives: Vec::new(),
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("derived");
    let made = run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ createPhotoShareLink(input: {{ workIds: ["{shown}", "{theirs}"], title: "Beach", password: "sand castle", allowDownload: false }}) {{ id token hasPassword itemCount }} }}"#
        ),
    )
    .await
    .expect("link");
    let link = &made["createPhotoShareLink"];
    assert_eq!(link["hasPassword"], true);
    assert_eq!(link["itemCount"], 1, "only the caller's own photos");
    let token = link["token"].as_str().unwrap().to_string();
    let id = link["id"].as_str().unwrap().to_string();
    let others = run(&w.schema, &w.friend, "{ photoShareLinks { id } }")
        .await
        .expect("links");
    assert_eq!(others["photoShareLinks"], json!([]));

    let open = |password: Option<&str>| {
        let password = password.map_or("null".to_string(), |p| format!("\"{p}\""));
        format!(
            r#"{{ publicPhotoShare(token: "{token}", password: {password}) {{ title ownerName allowDownload items {{ id thumbUrl downloadUrl }} }} }}"#
        )
    };
    let asked = anonymous(&w.schema, open(None)).await;
    assert_eq!(code(&asked).as_deref(), Some("SHARE_PASSWORD_REQUIRED"));
    let wrong = anonymous(&w.schema, open(Some("sand"))).await;
    assert_eq!(code(&wrong).as_deref(), Some("SHARE_PASSWORD_WRONG"));
    let right = anonymous(&w.schema, open(Some("sand castle"))).await;
    assert!(right.errors.is_empty(), "{:?}", right.errors);
    let shared = right.data.into_json().unwrap()["publicPhotoShare"].clone();
    assert_eq!(shared["title"], "Beach");
    assert_eq!(shared["ownerName"], "owner");
    let items = shared["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], shown.to_string());
    assert_eq!(items[0]["downloadUrl"], Value::Null);
    let thumb = items[0]["thumbUrl"].as_str().unwrap();
    assert!(
        thumb.starts_with(&format!("/photos/shared/{id}/{shown}/thumb?token=")),
        "{thumb}"
    );
    assert!(!format!("{shared}").contains(&hidden.to_string()));

    // A forged or unknown token opens nothing, and says no more than that.
    let mut forged = token.clone().into_bytes();
    forged[63] = if forged[63] == b'0' { b'1' } else { b'0' };
    let forged = String::from_utf8(forged).unwrap();
    for bad in [forged.as_str(), "nonsense", ""] {
        let none = anonymous(
            &w.schema,
            format!(r#"{{ publicPhotoShare(token: "{bad}") {{ title }} }}"#),
        )
        .await;
        assert!(none.errors.is_empty());
        assert_eq!(
            none.data.into_json().unwrap()["publicPhotoShare"],
            Value::Null
        );
    }

    // Guesses can't ride aliases of one query past the throttle.
    let aliased = (0..20)
        .map(|i| {
            format!(r#"g{i}: publicPhotoShare(token: "{token}", password: "guess{i}") {{ title }}"#)
        })
        .collect::<Vec<_>>()
        .join(" ");
    let aliased = anonymous(&w.schema, format!("{{ {aliased} }}")).await;
    assert!(
        aliased
            .errors
            .iter()
            .any(|e| e.message.contains("too complex")),
        "{:?}",
        aliased.errors
    );
    assert!(
        aliased
            .errors
            .iter()
            .all(|e| !e.message.contains("isn't right")),
        "no password was checked"
    );

    // Wrong passwords are throttled like sign-ins.
    let mut throttled = false;
    for _ in 0..8 {
        let response = anonymous(&w.schema, open(Some("guess"))).await;
        if response
            .errors
            .first()
            .is_some_and(|e| e.message.contains("too many"))
        {
            throttled = true;
            break;
        }
    }
    assert!(throttled, "guessing a password is slowed down");

    // An expired link opens nothing.
    let past = run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ createPhotoShareLink(input: {{ workIds: ["{shown}"], expiresAt: "2020-01-01T00:00:00Z" }}) {{ id }} }}"#),
    )
    .await;
    assert!(past.is_err(), "a link expires in the future");
    let expiring = run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ createPhotoShareLink(input: {{ workIds: ["{shown}"], allowDownload: true }}) {{ id token }} }}"#),
    )
    .await
    .expect("open link");
    let open_token = expiring["createPhotoShareLink"]["token"]
        .as_str()
        .unwrap()
        .to_string();
    let open_id = expiring["createPhotoShareLink"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let downloadable = anonymous(
        &w.schema,
        format!(r#"{{ publicPhotoShare(token: "{open_token}") {{ items {{ downloadUrl }} }} }}"#),
    )
    .await;
    assert!(
        downloadable.data.into_json().unwrap()["publicPhotoShare"]["items"][0]["downloadUrl"]
            .as_str()
            .is_some_and(|url| url.contains("/download?token="))
    );
    let link_id = noflex_core::ShareLinkId::from_uuid(uuid::Uuid::parse_str(&open_id).unwrap());
    let mut stored = w.store.get_share_link(link_id).await.unwrap().unwrap();
    stored.expires_at = Some(time::OffsetDateTime::now_utc() - time::Duration::minutes(1));
    w.store.update_share_link(&stored).await.expect("expire");
    let expired = anonymous(
        &w.schema,
        format!(r#"{{ publicPhotoShare(token: "{open_token}") {{ title }} }}"#),
    )
    .await;
    assert_eq!(
        expired.data.into_json().unwrap()["publicPhotoShare"],
        Value::Null
    );

    // Deleting a link closes it.
    let deleted = run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ deletePhotoShareLink(id: "{open_id}") {{ id }} }}"#),
    )
    .await
    .expect("delete");
    assert_eq!(deleted["deletePhotoShareLink"]["id"], open_id);
    let not_theirs = run(
        &w.schema,
        &w.friend,
        format!(r#"mutation {{ deletePhotoShareLink(id: "{id}") {{ id }} }}"#),
    )
    .await;
    assert_eq!(not_theirs.unwrap_err(), "link not found");
}

#[tokio::test]
async fn a_burst_shows_only_the_frames_its_viewer_may_see() {
    let w = world().await;
    let frames = [
        datetime!(2026-05-01 10:00:00 UTC),
        datetime!(2026-05-01 10:00:01 UTC),
        datetime!(2026-05-01 10:00:02 UTC),
    ];
    let mut burst = Vec::new();
    for (seed, taken) in (70..).zip(frames) {
        burst.push(land_in_burst(w.store.as_ref(), w.library, seed, taken, Some("b1")).await);
    }
    let cover = burst[0];
    let trashed = burst[2];
    run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ trashPhotos(workIds: ["{trashed}"]) {{ workId }} }}"#),
    )
    .await
    .expect("trash");
    // The cover alone is shared, in an album the friend is in.
    let album = run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ createPhotoAlbum(input: {{ title: "Burst", workIds: ["{cover}"] }}) {{ id }} }}"#
        ),
    )
    .await
    .expect("album");
    let album = album["createPhotoAlbum"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ addPhotoAlbumMember(id: "{album}", username: "friend", role: VIEWER) {{ userId }} }}"#
        ),
    )
    .await
    .expect("member");
    let frames_of = |who: &User| {
        let query =
            format!(r#"{{ photoAsset(workId: "{cover}") {{ burstFrames {{ workId }} }} }}"#);
        let schema = &w.schema;
        let who = who.clone();
        async move { ids(&run(schema, &who, query).await.expect("frames")["photoAsset"]["burstFrames"]) }
    };
    assert_eq!(
        frames_of(&w.owner).await,
        vec![cover.to_string(), burst[1].to_string()],
        "its owner sees every frame but the trashed one"
    );
    assert_eq!(
        frames_of(&w.friend).await,
        vec![cover.to_string()],
        "the album shares the cover, not the frames"
    );
}

/// Only its owner's URLs carry the version that lets a client keep what
/// they serve for good; a member's are asked after each time, so taking the
/// album back stops a kept copy being shown.
#[tokio::test]
async fn only_an_owners_photo_urls_are_versioned() {
    let w = world().await;
    let work = land(
        w.store.as_ref(),
        w.library,
        1,
        datetime!(2026-04-01 10:00 UTC),
    )
    .await;
    w.store
        .record_photo_derivation(
            work,
            noflex_storage::SealedUnder::Plain,
            &noflex_storage::Derivation::Made {
                thumbhash: vec![1],
                derivatives: Vec::new(),
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("pictures");
    let made = run(
        &w.schema,
        &w.owner,
        format!(
            r#"mutation {{ createPhotoAlbum(input: {{ title: "Shared", workIds: ["{work}"] }}) {{ id }} }}"#
        ),
    )
    .await
    .expect("album");
    let album = made["createPhotoAlbum"]["id"].as_str().unwrap().to_string();
    run(
        &w.schema,
        &w.owner,
        format!(r#"mutation {{ addPhotoAlbumMember(id: "{album}", username: "friend", role: VIEWER) {{ role }} }}"#),
    )
    .await
    .expect("member");
    async fn urls(w: &World, who: &User, work: noflex_core::WorkId) -> [String; 4] {
        let query = format!(
            r#"{{ photoAsset(workId: "{work}") {{ thumbUrl previewUrl posterUrl originalUrl }} }}"#
        );
        let asset = run(&w.schema, who, query).await.expect("asset");
        ["thumbUrl", "previewUrl", "posterUrl", "originalUrl"].map(|field| {
            asset["photoAsset"][field]
                .as_str()
                .expect(field)
                .to_string()
        })
    }
    let owners = urls(&w, &w.owner, work).await;
    let version = owners[0]
        .split_once("?v=")
        .and_then(|(_, rest)| rest.split('&').next())
        .expect("a version")
        .to_string();
    for url in &owners {
        assert!(
            url.ends_with(&format!("?v={version}"))
                || url.contains(&format!("?v={version}&token=")),
            "one version for all, ahead of any token: {url}"
        );
    }
    for url in urls(&w, &w.friend, work).await {
        assert!(!url.contains("v="), "a member's isn't versioned: {url}");
    }
}
