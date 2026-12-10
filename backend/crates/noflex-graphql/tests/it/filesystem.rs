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
        browses_people: false,
    }
}

async fn schema() -> NoflexSchema {
    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    build_schema(SchemaContext::new(Arc::new(store)))
}

async fn listing(schema: &NoflexSchema, user: &User, args: &str) -> async_graphql::Response {
    let query = format!(
        "{{ directoryListing({args}) {{ path parent truncated entries {{ name path hidden }} }} }}"
    );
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
    schema.execute(request).await
}

fn names(response: async_graphql::Response) -> Vec<String> {
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().unwrap();
    data["directoryListing"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap().to_owned())
        .collect()
}

fn code(response: &async_graphql::Response) -> Value {
    response.errors[0]
        .extensions
        .as_ref()
        .unwrap()
        .get("code")
        .unwrap()
        .clone()
        .into_json()
        .unwrap()
}

#[tokio::test]
async fn lists_subfolders_only_and_hides_dot_folders_unless_asked() {
    let schema = schema().await;
    let admin = user("admin", true);
    let root = tempfile::tempdir().unwrap();
    for dir in ["films", "Anime", ".staging"] {
        std::fs::create_dir(root.path().join(dir)).unwrap();
    }
    std::fs::write(root.path().join("notes.txt"), b"x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.path().join("films"), root.path().join("movies")).unwrap();
    let path = root.path().display();

    let shown = names(listing(&schema, &admin, &format!(r#"path: "{path}/./films/..""#)).await);
    #[cfg(unix)]
    assert_eq!(shown, ["Anime", "films", "movies"]);

    let all = listing(
        &schema,
        &admin,
        &format!(r#"path: "{path}", showHidden: true"#),
    )
    .await;
    let data = all.data.clone().into_json().unwrap();
    assert_eq!(data["directoryListing"]["path"], path.to_string());
    assert_eq!(
        data["directoryListing"]["parent"],
        root.path().parent().unwrap().display().to_string()
    );
    assert!(names(all).contains(&".staging".to_owned()));

    let file = listing(&schema, &admin, &format!(r#"path: "{path}/notes.txt""#)).await;
    assert_eq!(code(&file), "NOT_A_FOLDER");
    let missing = listing(&schema, &admin, &format!(r#"path: "{path}/gone""#)).await;
    assert_eq!(code(&missing), "NOT_FOUND");
    let relative = listing(&schema, &admin, r#"path: "srv/films""#).await;
    assert_eq!(code(&relative), "RELATIVE_PATH");
}

#[tokio::test]
async fn only_administrators_browse_the_server() {
    let schema = schema().await;
    let member = user("member", false);
    let response = listing(&schema, &member, r#"path: "/""#).await;
    assert_eq!(response.errors[0].message, "administrator required");
}

#[tokio::test]
async fn places_start_where_the_libraries_are() {
    let schema = schema().await;
    let admin = user("admin", true);
    let as_admin = |query: String| {
        Request::new(query)
            .data(Principal {
                user_id: admin.id,
                is_admin: true,
                session_id: None,
            })
            .data(RequestUser {
                user_id: admin.id,
                is_admin: true,
            })
    };
    let root = tempfile::tempdir().unwrap();
    let media = root.path().join("media");
    for dir in ["films", "shows"] {
        std::fs::create_dir_all(media.join(dir)).unwrap();
    }
    let folders = [
        media.join("films"),
        media.join("shows"),
        root.path().join("gone/music"),
    ]
    .map(|path| format!("{:?}", path.display().to_string()))
    .join(", ");
    let create = format!(
        r#"mutation {{ createLibrary(name: "All", kind: MIXED, paths: [{folders}]) {{ id }} }}"#
    );
    let response = schema.execute(as_admin(create)).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);

    let response = schema
        .execute(as_admin("{ folderPlaces { name path } }".into()))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().unwrap();
    let first = &data["folderPlaces"][0];
    assert_eq!(first["name"], "media");
    assert_eq!(first["path"], media.display().to_string());
    let paths: Vec<&str> = data["folderPlaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|place| place["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths
            .iter()
            .filter(|path| **path == media.display().to_string())
            .count(),
        1
    );
    assert!(!paths.iter().any(|path| path.ends_with("gone")));
}
