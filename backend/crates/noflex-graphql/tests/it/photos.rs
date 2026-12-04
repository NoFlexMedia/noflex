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
