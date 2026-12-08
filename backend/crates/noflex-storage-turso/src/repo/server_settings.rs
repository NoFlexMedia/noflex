// SPDX-License-Identifier: AGPL-3.0-only

use noflex_storage::{
    BackgroundPriority, PhotoVideoEffort, PhotoVideoEncoding, PhotoVideoPolicy,
    error::{StorageError, StorageResult},
};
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

pub(crate) async fn background_priority(
    conn: &Connection,
) -> StorageResult<Option<BackgroundPriority>> {
    let mut rows = conn
        .query("SELECT background_priority FROM server_settings", ())
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    col_text_opt(&row.get_value(0).map_err(map_turso)?)?
        .map(|priority| {
            BackgroundPriority::parse(&priority).ok_or_else(|| {
                StorageError::Backend(format!("unknown background priority: {priority}").into())
            })
        })
        .transpose()
}

pub(crate) async fn set_background_priority(
    conn: &Connection,
    priority: Option<BackgroundPriority>,
) -> StorageResult<()> {
    let priority = priority.map_or(Value::Null, |p| Value::Text(p.as_str().into()));
    conn.execute(
        "INSERT INTO server_settings (id, background_priority) VALUES (1, ?1) \
         ON CONFLICT(id) DO UPDATE SET background_priority = excluded.background_priority",
        vec![priority],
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

pub(crate) async fn disabled_plugins(conn: &Connection) -> StorageResult<Vec<String>> {
    let mut rows = conn
        .query("SELECT disabled_plugins FROM server_settings", ())
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(Vec::new());
    };
    Ok(col_text_opt(&row.get_value(0).map_err(map_turso)?)?
        .map(|plugins| parse_json(&plugins))
        .transpose()?
        .unwrap_or_default())
}

pub(crate) async fn set_disabled_plugins(
    conn: &Connection,
    plugins: &[String],
) -> StorageResult<()> {
    conn.execute(
        "INSERT INTO server_settings (id, disabled_plugins) VALUES (1, ?1) \
         ON CONFLICT(id) DO UPDATE SET disabled_plugins = excluded.disabled_plugins",
        vec![Value::Text(to_json(&plugins)?)],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn photo_video_policy(conn: &Connection) -> StorageResult<PhotoVideoPolicy> {
    let mut rows = conn
        .query(
            "SELECT photo_video_allowed, photo_video_max_effort FROM server_settings",
            (),
        )
        .await
        .map_err(map_turso)?;
    let mut policy = PhotoVideoPolicy::default();
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(policy);
    };
    if let Some(allowed) = col_text_opt(&row.get_value(0).map_err(map_turso)?)? {
        let names: Vec<String> = parse_json(&allowed)?;
        let allowed: Vec<_> = PhotoVideoEncoding::ALL
            .into_iter()
            .filter(|e| names.iter().any(|n| n == e.as_str()))
            .collect();
        if !allowed.is_empty() {
            policy.allowed = allowed;
        }
    }
    if let Some(effort) = col_text_opt(&row.get_value(1).map_err(map_turso)?)? {
        policy.max_effort = PhotoVideoEffort::parse(&effort).ok_or_else(|| {
            StorageError::Backend(format!("unknown video effort: {effort}").into())
        })?;
    }
    Ok(policy)
}

pub(crate) async fn set_photo_video_policy(
    conn: &Connection,
    policy: &PhotoVideoPolicy,
) -> StorageResult<()> {
    if policy.allowed.is_empty() {
        return Err(StorageError::InvalidInput(
            "allow at least one way to keep videos".into(),
        ));
    }
    let names: Vec<&str> = policy.allowed.iter().map(|e| e.as_str()).collect();
    conn.execute(
        "INSERT INTO server_settings (id, photo_video_allowed, photo_video_max_effort) \
         VALUES (1, ?1, ?2) ON CONFLICT(id) DO UPDATE SET \
             photo_video_allowed = excluded.photo_video_allowed, \
             photo_video_max_effort = excluded.photo_video_max_effort",
        vec![
            Value::Text(to_json(&names)?),
            Value::Text(policy.max_effort.as_str().into()),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}
