// SPDX-License-Identifier: AGPL-3.0-only

use noflex_storage::{
    PLUGIN_KV_MAX_BYTES, PLUGIN_KV_MAX_RECORDS, PluginKvApply, PluginKvEntry, PluginKvOp,
    PluginKvScope, PluginKvUsage,
    error::{StorageError, StorageResult},
};
use time::{OffsetDateTime, UtcOffset};
use turso::{Connection, Value};
use uuid::Uuid;

use crate::{
    convert::{col_blob, dt_to_text, text_to_dt, uuid_to_blob},
    error::{backend, backend_msg, map_turso},
};

const GET: &str = "SELECT key, value, revision, expires_at FROM plugin_kv \
    WHERE plugin_id = ?1 AND scope = ?2 AND key = ?3 AND (expires_at IS NULL OR expires_at > ?4)";

const REVISION: &str = "SELECT revision FROM plugin_kv \
    WHERE plugin_id = ?1 AND scope = ?2 AND key = ?3 AND (expires_at IS NULL OR expires_at > ?4)";

const PUT: &str = "INSERT INTO plugin_kv \
    (plugin_id, scope, key, user_id, value, revision, expires_at, size_bytes) \
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
    ON CONFLICT (plugin_id, scope, key) DO UPDATE SET value = excluded.value, \
        revision = excluded.revision, expires_at = excluded.expires_at, \
        size_bytes = excluded.size_bytes";

const DELETE: &str = "DELETE FROM plugin_kv WHERE plugin_id = ?1 AND scope = ?2 AND key = ?3";

const PURGE: &str = "DELETE FROM plugin_kv WHERE plugin_id = ?1 AND expires_at <= ?2";

/// Looks up a key without returning an expired value.
pub(crate) async fn get(
    conn: &Connection,
    plugin: &str,
    scope: PluginKvScope,
    key: &str,
) -> StorageResult<Option<PluginKvEntry>> {
    let scope = scope_key(scope);
    let now = dt_to_text(OffsetDateTime::now_utc())?;
    let mut rows = conn
        .query(GET, (plugin, scope, key.as_bytes(), now))
        .await
        .map_err(map_turso)?;
    rows.next()
        .await
        .map_err(map_turso)?
        .as_ref()
        .map(entry)
        .transpose()
}

/// Pages through live keys with the literal prefix in byte order.
pub(crate) async fn list(
    conn: &Connection,
    plugin: &str,
    scope: PluginKvScope,
    prefix: &str,
    after: Option<&str>,
    limit: u32,
) -> StorageResult<Vec<PluginKvEntry>> {
    let (lower, comparison) = match after {
        Some(after) if after >= prefix => (after, ">"),
        _ => (prefix, ">="),
    };
    let mut params = vec![
        Value::from(plugin),
        Value::Blob(scope_key(scope)),
        Value::from(lower.as_bytes()),
        Value::Text(dt_to_text(OffsetDateTime::now_utc())?),
        Value::from(limit),
    ];
    let mut end = prefix.as_bytes().to_vec();
    let upper = if let Some(last) = end.last_mut() {
        // The first byte string outside this prefix need not be valid UTF-8.
        *last += 1;
        params.push(Value::Blob(end));
        "AND key < ?6"
    } else {
        ""
    };
    let sql = format!(
        "SELECT key, value, revision, expires_at FROM plugin_kv \
         WHERE plugin_id = ?1 AND scope = ?2 AND key {comparison} ?3 {upper} \
           AND (expires_at IS NULL OR expires_at > ?4) ORDER BY key LIMIT ?5"
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut entries = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        entries.push(entry(&row)?);
    }
    Ok(entries)
}

/// Must run in a serial transaction, rolled back unless it returns `Applied`.
pub(crate) async fn apply(
    conn: &Connection,
    plugin: &str,
    scope: PluginKvScope,
    ops: &[PluginKvOp],
) -> StorageResult<PluginKvApply> {
    let scope = scope_key(scope);
    let scope = scope.as_slice();
    let user = (!scope.is_empty()).then_some(scope);
    let now = OffsetDateTime::now_utc();
    let cutoff = dt_to_text(now)?;
    let mut writes = false;
    for op in ops {
        if let PluginKvOp::Check { key, revision } = op {
            let mut rows = conn
                .query(REVISION, (plugin, scope, key.as_bytes(), cutoff.as_str()))
                .await
                .map_err(map_turso)?;
            let actual = rows
                .next()
                .await
                .map_err(map_turso)?
                .map(|row| row.get::<String>(0).map_err(map_turso))
                .transpose()?;
            if actual.as_ref() != revision.as_ref() {
                return Ok(PluginKvApply::Conflict);
            }
        } else {
            writes = true;
        }
    }
    if !writes {
        return Ok(PluginKvApply::Applied);
    }

    conn.execute(PURGE, (plugin, cutoff.as_str()))
        .await
        .map_err(map_turso)?;
    for op in ops {
        match op {
            PluginKvOp::Check { .. } => {}
            PluginKvOp::Put {
                key,
                value,
                expires_at,
            } if expires_at.is_none_or(|at| at > now) => {
                let expires_at = expires_at.map(expiry_text).transpose()?;
                let size = i64::try_from(key.len().saturating_add(value.len())).map_err(backend)?;
                conn.execute(
                    PUT,
                    (
                        plugin,
                        scope,
                        key.as_bytes(),
                        user,
                        value.as_slice(),
                        Uuid::now_v7().to_string(),
                        expires_at,
                        size,
                    ),
                )
                .await
                .map_err(map_turso)?;
            }
            PluginKvOp::Delete { key } | PluginKvOp::Put { key, .. } => {
                conn.execute(DELETE, (plugin, scope, key.as_bytes()))
                    .await
                    .map_err(map_turso)?;
            }
        }
    }

    let usage = usage_at(conn, plugin, &cutoff).await?;
    if usage.records > PLUGIN_KV_MAX_RECORDS || usage.bytes > PLUGIN_KV_MAX_BYTES {
        return Ok(PluginKvApply::Quota);
    }
    Ok(PluginKvApply::Applied)
}

/// Counts only live entries, including those in user scopes.
pub(crate) async fn usage(conn: &Connection, plugin: &str) -> StorageResult<PluginKvUsage> {
    usage_at(conn, plugin, &dt_to_text(OffsetDateTime::now_utc())?).await
}

async fn usage_at(conn: &Connection, plugin: &str, cutoff: &str) -> StorageResult<PluginKvUsage> {
    let mut rows = conn
        .query(
            "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM plugin_kv \
             WHERE plugin_id = ?1 AND (expires_at IS NULL OR expires_at > ?2)",
            (plugin, cutoff),
        )
        .await
        .map_err(map_turso)?;
    let row = rows
        .next()
        .await
        .map_err(map_turso)?
        .ok_or_else(|| backend_msg("missing plugin KV usage aggregate"))?;
    Ok(PluginKvUsage {
        records: u64::try_from(row.get::<i64>(0).map_err(map_turso)?).map_err(backend)?,
        bytes: u64::try_from(row.get::<i64>(1).map_err(map_turso)?).map_err(backend)?,
    })
}

/// Clears every scope for `plugin` and returns the live usage removed.
/// Must run in a serial transaction so no writer can change what the count covers.
pub(crate) async fn clear(conn: &Connection, plugin: &str) -> StorageResult<PluginKvUsage> {
    let removed = usage(conn, plugin).await?;
    conn.execute("DELETE FROM plugin_kv WHERE plugin_id = ?1", [plugin])
        .await
        .map_err(map_turso)?;
    Ok(removed)
}

fn scope_key(scope: PluginKvScope) -> Vec<u8> {
    match scope {
        PluginKvScope::Plugin => Vec::new(),
        PluginKvScope::User(id) => uuid_to_blob(id.into_uuid()),
    }
}

fn expiry_text(at: OffsetDateTime) -> StorageResult<String> {
    let at = at
        .checked_to_offset(UtcOffset::UTC)
        .filter(|at| (0..=9999).contains(&at.year()))
        .ok_or_else(|| StorageError::InvalidInput("plugin KV expiry is out of range".into()))?;
    dt_to_text(at)
}

fn entry(row: &turso::Row) -> StorageResult<PluginKvEntry> {
    let expires_at = row.get::<Option<String>>(3).map_err(map_turso)?;
    Ok(PluginKvEntry {
        key: String::from_utf8(col_blob(&row.get_value(0).map_err(map_turso)?)?.to_vec())
            .map_err(backend)?,
        value: col_blob(&row.get_value(1).map_err(map_turso)?)?.to_vec(),
        revision: row.get(2).map_err(map_turso)?,
        expires_at: expires_at.as_deref().map(text_to_dt).transpose()?,
    })
}
