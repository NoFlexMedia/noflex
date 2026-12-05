// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use async_graphql::Request;
use noflex_auth::Principal;
use noflex_core::UserId;
use noflex_graphql::{NoflexSchema, SchemaContext, build_schema};
use noflex_storage::{RequestUser, Storage, domain::User};
use noflex_storage_turso::TursoStore;
use serde_json::Value;
use time::OffsetDateTime;

fn user(name: &str, is_admin: bool) -> User {
    User {
        id: UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: "argon2id$placeholder".into(),
        is_admin,
        role: if is_admin {
            noflex_core::UserRole::Admin
        } else {
            noflex_core::UserRole::User
        },
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
    }
}

async fn run(
    schema: &NoflexSchema,
    user: &User,
    query: impl Into<String>,
) -> Result<Value, String> {
    let request = Request::new(query)
        .data(Principal {
            user_id: user.id,
            is_admin: user.is_admin,
            session_id: None,
        })
        .data(RequestUser {
            user_id: user.id,
            is_admin: user.is_admin,
        });
    let response = schema.execute(request).await;
    match response.errors.first() {
        Some(error) => Err(error.message.clone()),
        None => Ok(response.data.into_json().expect("json")),
    }
}

async fn schema() -> (NoflexSchema, User, User) {
    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    let admin = user("admin", true);
    let member = user("member", false);
    store.upsert_user(&admin).await.expect("admin");
    store.upsert_user(&member).await.expect("member");
    (
        build_schema(SchemaContext::new(Arc::new(store))),
        admin,
        member,
    )
}

const CREATE: &str = r#"mutation { createPhotoLibrary(name: "Camera Roll") { libraryId defaultFidelity library { name kind } } }"#;

#[tokio::test]
async fn creating_a_photo_library_needs_an_administrators_leave() {
    let (schema, admin, member) = schema().await;
    let own = run(
        &schema,
        &member,
        "{ photoPolicy { canCreateLibrary } photoLibrary { libraryId } }",
    )
    .await
    .expect("own policy");
    assert_eq!(own["photoPolicy"]["canCreateLibrary"], false);
    assert!(own["photoLibrary"].is_null());
    let refused = run(&schema, &member, CREATE)
        .await
        .expect_err("no leave yet");
    assert!(refused.contains("administrator"), "{refused}");
    assert!(
        run(
            &schema,
            &member,
            format!(
                r#"{{ photoPolicy(userId: "{}") {{ canCreateLibrary }} }}"#,
                admin.id.into_uuid()
            )
        )
        .await
        .is_err(),
        "someone else's policy is for administrators"
    );

    let set = format!(
        r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, quotaBytes: 1000, allowOriginal: false, allowPregeneratedPreviews: true }}) {{ quotaBytes }} }}"#,
        member.id.into_uuid()
    );
    assert!(run(&schema, &member, &set).await.is_err(), "admin only");
    assert_eq!(
        run(&schema, &admin, &set).await.expect("set")["setPhotoPolicy"]["quotaBytes"],
        1000
    );

    let created = run(&schema, &member, CREATE).await.expect("create");
    assert_eq!(
        created["createPhotoLibrary"]["defaultFidelity"],
        "OPTIMIZED"
    );
    assert_eq!(created["createPhotoLibrary"]["library"]["kind"], "PHOTOS");
    let refused = run(&schema, &member, CREATE).await.expect_err("one each");
    assert!(refused.contains("already"), "{refused}");

    run(&schema, &admin, CREATE)
        .await
        .expect("administrators need no leave");
}

#[tokio::test]
async fn a_photo_library_is_hidden_from_administrators() {
    let (schema, admin, member) = schema().await;
    let set = format!(
        r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, allowOriginal: true, allowPregeneratedPreviews: true }}) {{ userId }} }}"#,
        member.id.into_uuid()
    );
    run(&schema, &admin, &set).await.expect("policy");
    let created = run(&schema, &member, CREATE).await.expect("create");
    let id = created["createPhotoLibrary"]["libraryId"]
        .as_str()
        .unwrap()
        .to_string();

    let ids = |data: &Value| -> Vec<String> {
        data["libraries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|library| library["id"].as_str().unwrap().to_string())
            .collect()
    };
    let mine = run(&schema, &member, "{ libraries { id } }")
        .await
        .expect("mine");
    assert_eq!(ids(&mine), vec![id.clone()]);
    let admins = run(&schema, &admin, "{ libraries { id } }")
        .await
        .expect("admin's");
    assert!(!ids(&admins).contains(&id));
    let by_id = run(
        &schema,
        &admin,
        format!(r#"{{ library(id: "{id}") {{ id }} }}"#),
    )
    .await
    .expect("by id");
    assert!(by_id["library"].is_null());

    for mutation in [
        format!(r#"mutation {{ updateLibrary(id: "{id}", name: "Mine now") {{ id }} }}"#),
        format!(r#"mutation {{ deleteLibrary(id: "{id}") {{ id }} }}"#),
        format!(r#"mutation {{ updateLibraryConfig(id: "{id}", watchEnabled: true) {{ id }} }}"#),
        format!(
            r#"mutation {{ updateUser(id: "{}", libraryIds: ["{id}"]) {{ id }} }}"#,
            admin.id.into_uuid()
        ),
    ] {
        let refused = run(&schema, &admin, &mutation).await.expect_err(&mutation);
        assert!(refused.contains("not found"), "{mutation}: {refused}");
    }

    let renamed = run(
        &schema,
        &member,
        r#"mutation { renamePhotoLibrary(name: "Phone") { library { name } } updatePhotoLibrary(input: { defaultFidelity: ORIGINAL, originalGraceDays: 14, pregeneratePreviews: false }) { defaultFidelity originalGraceDays } }"#,
    )
    .await
    .expect("owner manages it");
    assert_eq!(renamed["renamePhotoLibrary"]["library"]["name"], "Phone");
    assert_eq!(renamed["updatePhotoLibrary"]["originalGraceDays"], 14);
    assert!(
        run(
            &schema,
            &member,
            r#"mutation { updatePhotoLibrary(input: { defaultFidelity: ORIGINAL, originalGraceDays: 4000, pregeneratePreviews: false }) { libraryId } }"#,
        )
        .await
        .is_err()
    );
}

async fn errors(
    schema: &NoflexSchema,
    user: &User,
    query: impl Into<String>,
) -> Vec<async_graphql::ServerError> {
    let request = Request::new(query)
        .data(Principal {
            user_id: user.id,
            is_admin: user.is_admin,
            session_id: None,
        })
        .data(RequestUser {
            user_id: user.id,
            is_admin: user.is_admin,
        });
    schema.execute(request).await.errors
}

fn begin(sha: &str, size: u64, name: &str) -> String {
    format!(
        r#"mutation {{ beginPhotoUpload(input: {{ fileName: "{name}", sizeBytes: {size}, sha256: "{sha}", deviceAssetId: "local-1" }}) {{ status uploadId url existing {{ workId }} }} }}"#
    )
}

#[tokio::test]
async fn beginning_an_upload_dedupes_resumes_and_holds_to_the_quota() {
    let (schema, admin, member) = schema().await;
    let refused = run(&schema, &member, begin(&"a".repeat(64), 10, "a.jpg"))
        .await
        .expect_err("no library yet");
    assert!(refused.contains("Photos library"), "{refused}");
    run(
        &schema,
        &admin,
        format!(
            r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, quotaBytes: 1000, allowOriginal: true, allowPregeneratedPreviews: true }}) {{ userId }} }}"#,
            member.id.into_uuid()
        ),
    )
    .await
    .expect("policy");
    run(&schema, &member, CREATE).await.expect("library");

    let first = run(
        &schema,
        &member,
        begin(&"a".repeat(64), 600, "IMG_0001.HEIC"),
    )
    .await
    .expect("begin");
    let started = &first["beginPhotoUpload"];
    assert_eq!(started["status"], "NEW");
    let id = started["uploadId"].as_str().expect("id").to_string();
    assert_eq!(started["url"], format!("/photos/uploads/{id}"));

    let again = run(&schema, &member, begin(&"A".repeat(64), 600, "copy.HEIC"))
        .await
        .expect("again");
    assert_eq!(again["beginPhotoUpload"]["status"], "RESUME");
    assert_eq!(again["beginPhotoUpload"]["uploadId"], id.as_str());

    let over = errors(&schema, &member, begin(&"b".repeat(64), 500, "big.mp4")).await;
    let extensions = over[0].extensions.as_ref().expect("code");
    assert_eq!(
        extensions.get("code"),
        Some(&async_graphql::Value::from("PHOTO_QUOTA_EXCEEDED"))
    );
    assert_eq!(
        extensions.get("usedBytes"),
        Some(&async_graphql::Value::from(600))
    );

    for (sha, size, name) in [
        ("xyz".to_string(), 10, "a.jpg"),
        ("c".repeat(64), 0, "a.jpg"),
        ("c".repeat(64), 10, "notes.txt"),
        ("c".repeat(64), 10, "../a.jpg"),
    ] {
        assert!(
            run(&schema, &member, begin(&sha, size, name))
                .await
                .is_err(),
            "{name} {size} {sha}"
        );
    }

    let present = run(
        &schema,
        &member,
        format!(
            r#"{{ photoChecksumsPresent(checksums: ["{}"]) }}"#,
            "a".repeat(64)
        ),
    )
    .await
    .expect("present");
    assert_eq!(present["photoChecksumsPresent"], serde_json::json!([]));
    let usage = run(
        &schema,
        &member,
        "{ photoLibrary { quotaBytes usage { storedBytes reservedBytes } } }",
    )
    .await
    .expect("usage");
    assert_eq!(usage["photoLibrary"]["quotaBytes"], 1000);
    assert_eq!(usage["photoLibrary"]["usage"]["reservedBytes"], 600);
}
