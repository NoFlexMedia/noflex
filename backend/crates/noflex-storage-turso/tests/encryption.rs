// SPDX-License-Identifier: AGPL-3.0-only
//
// A database made with a key: nothing of it reads on disk, it opens again
// only with that key, and its backups are as sealed as it is.

use noflex_core::{UserId, UserRole};
use noflex_storage::{PluginKvApply, PluginKvOp, PluginKvScope, Storage, domain::User};
use noflex_storage_turso::{TursoOptions, TursoStore};
use tempfile::TempDir;
use time::OffsetDateTime;

const KEY: [u8; 32] = [7; 32];

fn options(key: [u8; 32]) -> TursoOptions {
    TursoOptions {
        encryption_key: Some(key),
        ..TursoOptions::default()
    }
}

fn user(name: &str) -> User {
    User {
        id: UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: "argon2id$placeholder".into(),
        is_admin: false,
        role: UserRole::User,
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
    }
}

/// Every file Turso keeps for `db`, read whole.
fn on_disk(dir: &std::path::Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(dir).expect("dir") {
        bytes.extend(std::fs::read(entry.expect("entry").path()).expect("read"));
    }
    bytes
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[tokio::test]
async fn an_encrypted_database_reads_only_with_its_key() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("noflex.db");
    let someone = user("marguerite-unmistakable");
    let scope = PluginKvScope::User(someone.id);
    let secret = b"opaque plugin state in the backup";
    let record;
    {
        let store = TursoStore::open_with_options(&path, options(KEY))
            .await
            .expect("create");
        store.migrate().await.expect("migrate");
        store.upsert_user(&someone).await.expect("user");
        let result = store
            .plugin_kv_apply(
                "kv-backup",
                scope,
                &[PluginKvOp::Put {
                    key: "state".into(),
                    value: secret.to_vec(),
                    expires_at: None,
                }],
            )
            .await
            .expect("write plugin state");
        assert_eq!(result, PluginKvApply::Applied);
        record = store
            .plugin_kv_get("kv-backup", scope, "state")
            .await
            .expect("read plugin state");
        assert_eq!(record.as_ref().expect("record").value, secret);
    }
    let bytes = on_disk(dir.path());
    assert!(!contains(&bytes, b"marguerite-unmistakable"));
    assert!(!contains(&bytes, secret));
    assert!(!contains(&bytes, b"CREATE TABLE"));
    assert!(!contains(&bytes, b"SQLite format 3"));

    assert!(
        TursoStore::open_with_options(&path, options([8; 32]))
            .await
            .is_err(),
        "a wrong key opens nothing"
    );

    let store = TursoStore::open_with_options(&path, options(KEY))
        .await
        .expect("reopen");
    store.migrate().await.expect("migrate again");
    let found = store.get_user(someone.id).await.expect("read");
    assert_eq!(
        found.map(|user| user.username),
        Some(someone.username.clone())
    );

    let mut backup = Vec::new();
    store.backup_to(&mut backup).await.expect("backup");
    assert!(!contains(&backup, b"marguerite-unmistakable"));
    assert!(!contains(&backup, secret));
    let restored_dir = TempDir::new().expect("tempdir");
    let restored = restored_dir.path().join("noflex.db");
    std::fs::write(&restored, &backup).expect("restore");
    let store = TursoStore::open_with_options(&restored, options(KEY))
        .await
        .expect("open the backup with the key");
    let found = store.get_user(someone.id).await.expect("read backup");
    assert_eq!(found.map(|user| user.username), Some(someone.username));
    let restored = store
        .plugin_kv_get("kv-backup", scope, "state")
        .await
        .expect("read backup state");
    assert_eq!(restored, record);
}
