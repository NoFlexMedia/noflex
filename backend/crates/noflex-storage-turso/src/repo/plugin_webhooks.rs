// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::UserId;
use noflex_storage::{domain::PluginWebhook, error::StorageResult};
use turso::{Connection, Row, Value};

use crate::{
    convert::{blob_to_uuid, col_blob, col_text, dt_to_text, text_to_dt, uuid_to_blob},
    error::map_turso,
};

const COLUMNS: &str = "plugin_id, route_key, user_id, selector, token_hash, created_at";

fn user(user: UserId) -> Value {
    Value::Blob(uuid_to_blob(user.into_uuid()))
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn row_to_webhook(row: &Row) -> StorageResult<PluginWebhook> {
    let value = |i| row.get_value(i).map_err(map_turso);
    Ok(PluginWebhook {
        plugin_id: col_text(&value(0)?)?.to_owned(),
        route_key: col_text(&value(1)?)?.to_owned(),
        user_id: UserId::from_uuid(blob_to_uuid(col_blob(&value(2)?)?)?),
        selector: col_text(&value(3)?)?.to_owned(),
        token_hash: col_text(&value(4)?)?.to_owned(),
        created_at: text_to_dt(col_text(&value(5)?)?)?,
    })
}

async fn query(
    conn: &Connection,
    sql: &str,
    params: Vec<Value>,
) -> StorageResult<Vec<PluginWebhook>> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    let mut webhooks = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        webhooks.push(row_to_webhook(&row)?);
    }
    Ok(webhooks)
}

pub(crate) async fn by_selector(
    conn: &Connection,
    selector: &str,
) -> StorageResult<Option<PluginWebhook>> {
    let sql = format!("SELECT {COLUMNS} FROM plugin_webhooks WHERE selector = ?1");
    Ok(query(conn, &sql, vec![text(selector)]).await?.pop())
}

pub(crate) async fn for_user(conn: &Connection, id: UserId) -> StorageResult<Vec<PluginWebhook>> {
    let sql = format!("SELECT {COLUMNS} FROM plugin_webhooks WHERE user_id = ?1");
    query(conn, &sql, vec![user(id)]).await
}

/// Replace the user's webhook for the route. Run in a serial transaction:
/// the row references a user a concurrent delete could take.
pub(crate) async fn put(conn: &Connection, webhook: &PluginWebhook) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM plugin_webhooks WHERE plugin_id = ?1 AND route_key = ?2 AND user_id = ?3",
        vec![
            text(&webhook.plugin_id),
            text(&webhook.route_key),
            user(webhook.user_id),
        ],
    )
    .await
    .map_err(map_turso)?;
    conn.execute(
        &format!("INSERT INTO plugin_webhooks ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"),
        vec![
            text(&webhook.plugin_id),
            text(&webhook.route_key),
            user(webhook.user_id),
            text(&webhook.selector),
            text(&webhook.token_hash),
            Value::Text(dt_to_text(webhook.created_at)?),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn delete(
    conn: &Connection,
    id: UserId,
    plugin_id: &str,
    route_key: &str,
) -> StorageResult<Option<PluginWebhook>> {
    let sql = format!(
        "DELETE FROM plugin_webhooks WHERE plugin_id = ?1 AND route_key = ?2 AND user_id = ?3 \
         RETURNING {COLUMNS}"
    );
    Ok(
        query(conn, &sql, vec![text(plugin_id), text(route_key), user(id)])
            .await?
            .pop(),
    )
}

/// Drop `plugin_id`'s webhooks for every route but `granted`, whose public
/// grant was just replaced.
pub(crate) async fn keep_only(
    conn: &Connection,
    plugin_id: &str,
    granted: &[String],
) -> StorageResult<()> {
    let mut params = vec![text(plugin_id)];
    params.extend(granted.iter().map(|key| text(key)));
    let placeholders = (2..=params.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = if granted.is_empty() {
        "DELETE FROM plugin_webhooks WHERE plugin_id = ?1".to_owned()
    } else {
        format!(
            "DELETE FROM plugin_webhooks WHERE plugin_id = ?1 AND route_key NOT IN ({placeholders})"
        )
    };
    conn.execute(&sql, params).await.map_err(map_turso)?;
    Ok(())
}
