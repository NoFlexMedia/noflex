// SPDX-License-Identifier: AGPL-3.0-only
//
// Apply migration scripts in lexical order. Each script is identified by its
// filename; the filename is recorded in `schema_meta` so that subsequent
// `migrate()` calls are idempotent.

use noflex_storage::error::StorageResult;
use turso::Connection;

use crate::error::map_turso;

/// `(filename, sql)` pairs in lexical order. 0001 is the schema squashed
/// before the first release; add new migrations after it — never edit a
/// migration that has shipped.
pub(crate) const MIGRATIONS: &[(&str, &str)] = &[
    ("0001_init.sql", include_str!("../migrations/0001_init.sql")),
    (
        "0002_device_series_subscriptions.sql",
        include_str!("../migrations/0002_device_series_subscriptions.sql"),
    ),
    (
        "0003_disabled_plugins.sql",
        include_str!("../migrations/0003_disabled_plugins.sql"),
    ),
    (
        "0004_watch_room_editions.sql",
        include_str!("../migrations/0004_watch_room_editions.sql"),
    ),
];

const META_KEY_PREFIX: &str = "migration:";

pub(crate) async fn apply_all(conn: &Connection) -> StorageResult<u32> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS schema_meta (\
            key   TEXT PRIMARY KEY,\
            value TEXT NOT NULL\
        )",
        (),
    )
    .await
    .map_err(map_turso)?;

    let mut applied = 0u32;
    for (name, sql) in MIGRATIONS {
        if is_applied(conn, name).await? {
            continue;
        }
        let tx = turso::transaction::Transaction::new_unchecked(
            conn,
            turso::transaction::TransactionBehavior::Immediate,
        )
        .await
        .map_err(map_turso)?;
        let result = async {
            conn.execute_batch(*sql).await.map_err(map_turso)?;
            record_applied(conn, name).await
        }
        .await;
        match result {
            Ok(()) => tx.commit().await.map_err(map_turso)?,
            Err(error) => {
                let _ = tx.rollback().await;
                return Err(error);
            }
        }
        applied += 1;
    }
    Ok(applied)
}

pub(crate) async fn schema_version(conn: &Connection) -> StorageResult<u32> {
    let mut count = 0u32;
    for (name, _) in MIGRATIONS {
        if is_applied(conn, name).await? {
            count += 1;
        }
    }
    Ok(count)
}

async fn is_applied(conn: &Connection, name: &str) -> StorageResult<bool> {
    let key = format!("{META_KEY_PREFIX}{name}");
    let mut rows = conn
        .query("SELECT 1 FROM schema_meta WHERE key = ?1", vec![key])
        .await
        .map_err(map_turso)?;
    Ok(rows.next().await.map_err(map_turso)?.is_some())
}

async fn record_applied(conn: &Connection, name: &str) -> StorageResult<()> {
    let key = format!("{META_KEY_PREFIX}{name}");
    conn.execute(
        "INSERT INTO schema_meta(key, value) VALUES (?1, ?2)",
        vec![
            turso::Value::Text(key),
            turso::Value::Text("ok".to_string()),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use noflex_core::DeviceId;
    use noflex_storage::Storage;
    use tempfile::TempDir;

    use super::{MIGRATIONS, record_applied};
    use crate::TursoStore;

    #[tokio::test]
    async fn series_subscriptions_migration_keeps_device_preferences() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("upgrade.db");
        let device = DeviceId::from_uuid(uuid::Uuid::from_u128(2));
        let before = {
            let store = TursoStore::open(&path).await.expect("open v1");
            let conn = store.writers.acquire().await.expect("writer");
            let (name, sql) = MIGRATIONS[0];
            conn.execute_batch(sql).await.expect("v1 schema");
            record_applied(&conn, name).await.expect("record v1");
            conn.execute_batch(
                "INSERT INTO users (id, username, password_hash, is_admin, created_at) \
                 VALUES (X'00000000000000000000000000000001', 'viewer', '', 0, '2026-01-01T00:00:00Z'); \
                 INSERT INTO devices (id, user_id, name, client, capabilities_json, \
                     smart_transcode, max_bitrate_bps, smart_downloads, download_budget_bytes, \
                     downloads_wifi_only, created_at, last_seen_at) VALUES ( \
                     X'00000000000000000000000000000002', X'00000000000000000000000000000001', \
                     'Phone', 'App', '{\"max_height\":1080}', 1, 8000000, 1, 100000000, 0, \
                     '2026-01-01T00:00:00Z', '2026-01-02T00:00:00Z')",
            )
            .await
            .expect("v1 device");
            drop(conn);
            assert_eq!(store.health().await.expect("v1 health").schema_version, 1);
            store
                .get_device(device)
                .await
                .expect("read v1")
                .expect("v1 device")
        };

        let store = TursoStore::open(&path).await.expect("reopen v1");
        store.migrate().await.expect("migrate to latest");
        store.migrate().await.expect("repeat migration");
        assert_eq!(
            store.health().await.expect("latest health").schema_version,
            MIGRATIONS.len() as u32
        );
        let after = store
            .get_device(device)
            .await
            .expect("read v2")
            .expect("v2 device");
        assert_eq!(
            serde_json::to_value(after).expect("v2 preferences"),
            serde_json::to_value(before).expect("v1 preferences"),
        );
        assert!(
            store
                .device_series_subscriptions(device)
                .await
                .expect("list subscriptions")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn watch_room_editions_migration_backfills_edition_id() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("watch_rooms_upgrade.db");
        let room_id = noflex_core::WatchRoomId::from_uuid(uuid::Uuid::from_u128(10));
        let host_id = noflex_core::UserId::from_uuid(uuid::Uuid::from_u128(11));
        let edition_id = noflex_core::EditionId::from_uuid(uuid::Uuid::from_u128(12));
        let media_id = noflex_core::MediaFileId::from_uuid(uuid::Uuid::from_u128(13));
        {
            let store = TursoStore::open(&path).await.expect("open pre-0004");
            let conn = store.writers.acquire().await.expect("writer");
            for (name, sql) in &MIGRATIONS[..3] {
                conn.execute_batch(sql).await.expect("apply migration");
                record_applied(&conn, name).await.expect("record migration");
            }
            conn.execute_batch(
                "INSERT INTO users (id, username, password_hash, is_admin, created_at) \
                 VALUES (X'0000000000000000000000000000000b', 'host', '', 1, '2026-01-01T00:00:00Z'); \
                 INSERT INTO libraries (id, name, kind, paths_json) \
                 VALUES (X'00000000000000000000000000000020', 'Films', 'movie', '[\"/films\"]'); \
                 INSERT INTO works (id, library_id, kind, title, sort_title, added_at, updated_at) \
                 VALUES (X'00000000000000000000000000000021', X'00000000000000000000000000000020', 'movie', 'Film', 'Film', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'); \
                 INSERT INTO editions (id, work_id, name) \
                 VALUES (X'0000000000000000000000000000000c', X'00000000000000000000000000000021', 'Theatrical'); \
                 INSERT INTO media_files (id, edition_id, path, size_bytes, mtime) \
                 VALUES (X'0000000000000000000000000000000d', X'0000000000000000000000000000000c', '/films/film.mkv', 100, '2026-01-01T00:00:00Z'); \
                 INSERT INTO watch_rooms (id, host_user_id, media_file_id, state, position_ms, sequence, created_at, updated_at) \
                 VALUES (X'0000000000000000000000000000000a', X'0000000000000000000000000000000b', X'0000000000000000000000000000000d', 'paused', 42000, 3, '2026-01-01T00:00:00Z', '2026-01-01T00:01:00Z'); \
                 INSERT INTO watch_room_members (room_id, user_id, joined_at) \
                 VALUES (X'0000000000000000000000000000000a', X'0000000000000000000000000000000b', '2026-01-01T00:00:00Z');"
            )
            .await
            .expect("seed v3 watch room");
        }

        let store = TursoStore::open(&path).await.expect("reopen");
        store.migrate().await.expect("migrate to 0004");
        let room = store
            .get_watch_room(room_id)
            .await
            .expect("get room")
            .expect("room kept");
        assert_eq!(room.host_user_id, host_id);
        assert_eq!(room.edition_id, edition_id);
        assert_eq!(room.media_file_id, Some(media_id));
        assert_eq!(room.position_ms, 42_000);
        assert_eq!(room.sequence, 3);
        let members = store
            .list_watch_room_members(room_id)
            .await
            .expect("members");
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].user_id, host_id);
    }
}
