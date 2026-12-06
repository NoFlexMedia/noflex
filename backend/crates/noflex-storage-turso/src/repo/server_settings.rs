// SPDX-License-Identifier: AGPL-3.0-only

use noflex_storage::error::StorageResult;
use turso::{Connection, Value};

use crate::{
    convert::{col_int, col_text_opt, parse_json, to_json},
    error::map_turso,
};

pub(crate) async fn downloads_allowed(conn: &Connection) -> StorageResult<bool> {
    let mut rows = conn
        .query("SELECT downloads_allowed FROM server_settings", ())
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(true);
    };
    Ok(col_int(&row.get_value(0).map_err(map_turso)?)? != 0)
}

pub(crate) async fn set_downloads_allowed(conn: &Connection, allowed: bool) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO server_settings (id, downloads_allowed) VALUES (1, ?1) \
         ON CONFLICT(id) DO UPDATE SET downloads_allowed = excluded.downloads_allowed",
        vec![Value::Integer(i64::from(allowed))],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn local_urls(conn: &Connection) -> StorageResult<Option<Vec<String>>> {
    let mut rows = conn
        .query("SELECT local_urls FROM server_settings", ())
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    col_text_opt(&row.get_value(0).map_err(map_turso)?)?
        .map(|urls| parse_json(&urls))
        .transpose()
}

pub(crate) async fn set_local_urls(
    conn: &Connection,
    urls: Option<&[String]>,
) -> StorageResult<()> {
    let urls = urls
        .map(|urls| to_json(&urls))
        .transpose()?
        .map_or(Value::Null, Value::Text);
    conn.execute(
        "INSERT INTO server_settings (id, local_urls) VALUES (1, ?1) \
         ON CONFLICT(id) DO UPDATE SET local_urls = excluded.local_urls",
        vec![urls],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn enabled_models(conn: &Connection) -> StorageResult<Vec<String>> {
    let mut rows = conn
        .query("SELECT enabled_models FROM server_settings", ())
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(Vec::new());
    };
    Ok(col_text_opt(&row.get_value(0).map_err(map_turso)?)?
        .map(|models| parse_json(&models))
        .transpose()?
        .unwrap_or_default())
}

pub(crate) async fn set_enabled_models(conn: &Connection, models: &[String]) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO server_settings (id, enabled_models) VALUES (1, ?1) \
         ON CONFLICT(id) DO UPDATE SET enabled_models = excluded.enabled_models",
        vec![Value::Text(to_json(&models)?)],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}
