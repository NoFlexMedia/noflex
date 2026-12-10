// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashMap;

use noflex_core::{MediaFileId, PlayTarget, PlayTargetKind, UserId, WorkId};
use noflex_storage::{
    domain::{HistoryPage, HistoryRow, UserData, UserStateEntry, UserStateImport, WatchedWork},
    error::{StorageError, StorageResult},
    query::{Page, PageCursor},
};
use time::OffsetDateTime;
use turso::{Connection, Value};
use uuid::Uuid;

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_int_opt, col_real_opt, col_text, col_text_opt,
        dt_to_text, text_to_dt, uuid_to_blob,
    },
    error::{backend_msg, map_turso},
};

// A write from this server takes back whatever it changes from the import
// that set it, so a plugin's sync reads it as this server's.
const UPSERT: &str = "INSERT INTO user_data (\
    user_id, target_kind, target_id, played, position_ms, play_count, rating, favorite, \
    last_played, played_at, book_locator, book_progress, playback_speed, favorited_at, hidden_at\
) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15) \
ON CONFLICT(user_id, target_kind, target_id) DO UPDATE SET \
    played_source = CASE WHEN excluded.played IS user_data.played \
        AND excluded.played_at IS user_data.played_at THEN user_data.played_source END, \
    favorite_source = CASE WHEN excluded.favorite IS user_data.favorite \
        THEN user_data.favorite_source END, \
    rating_source = CASE WHEN excluded.rating IS user_data.rating \
        THEN user_data.rating_source END, \
    played = excluded.played, \
    position_ms = excluded.position_ms, \
    play_count = excluded.play_count, \
    rating = excluded.rating, \
    favorite = excluded.favorite, \
    last_played = excluded.last_played, \
    played_at = excluded.played_at, \
    book_locator = excluded.book_locator, \
    book_progress = excluded.book_progress, \
    playback_speed = excluded.playback_speed, \
    favorited_at = excluded.favorited_at, \
    hidden_at = CASE WHEN excluded.hidden_at IS NULL THEN NULL \
        ELSE COALESCE(user_data.hidden_at, excluded.hidden_at) END";

const GET: &str = "SELECT played, position_ms, play_count, rating, favorite, last_played, played_at, \
    book_locator, book_progress, playback_speed, favorited_at, hidden_at FROM user_data WHERE user_id = ?1 AND target_kind = ?2 AND target_id = ?3";

// A track stopped partway isn't something to resume from Home: music picks up
// from its play queue.
const RESUMABLE_NON_EPISODES: &str = "SELECT ud.target_id, ud.last_played \
    FROM user_data ud JOIN works w ON w.id = ud.target_id \
    WHERE ud.user_id = ?1 AND ud.target_kind = 'work' AND ud.played = 0 \
        AND (ud.position_ms > 0 OR ud.book_progress > 0) AND ud.last_played IS NOT NULL \
        AND w.kind NOT IN ('episode', 'track')";

const EPISODE_ACTIVITY: &str = "SELECT e.id, season.parent_id, e.parent_index, e.index_number, \
    e.index_end, ud.played, ud.last_played \
    FROM user_data ud \
    JOIN works e ON e.id = ud.target_id \
    JOIN works season ON season.id = e.parent_id \
    WHERE ud.user_id = ?1 AND ud.target_kind = 'work' AND e.kind = 'episode' \
        AND ud.last_played IS NOT NULL AND season.parent_id IS NOT NULL \
        AND (ud.played = 1 OR ud.position_ms > 0)";

// Take the first match down each season's index so the series sort sees at
// most one episode per season.
const NEXT_EPISODE: &str = "SELECT latest.series_id, next.id, next.added_at \
    FROM latest CROSS JOIN works next ON next.id = (\
        SELECT e.id FROM works season INDEXED BY works_parent_idx \
        CROSS JOIN works e ON e.id = (\
            SELECT candidate.id FROM works candidate INDEXED BY works_parent_idx \
            LEFT JOIN user_data ud ON ud.user_id = ?1 AND ud.target_kind = 'work' \
                AND ud.target_id = candidate.id \
            WHERE candidate.parent_id = season.id AND candidate.kind = 'episode' \
                AND candidate.parent_index >= max(1, latest.season_number) \
                AND (candidate.parent_index > latest.season_number \
                    OR candidate.index_number > latest.episode_end) \
                AND COALESCE(ud.played, 0) = 0 \
            ORDER BY candidate.parent_index, candidate.index_number LIMIT 1\
        ) \
        WHERE season.parent_id = latest.series_id \
        ORDER BY e.parent_index, e.index_number LIMIT 1\
    )";

const NEXT_EPISODE_CHUNK: usize = 200;

const EPISODES_AFTER: &str = "SELECT e.id \
    FROM works e \
    JOIN works season ON season.id = e.parent_id \
    WHERE season.parent_id = ?1 AND e.kind = 'episode' AND e.parent_index > 0 \
        AND (e.parent_index > ?2 OR (e.parent_index = ?2 AND e.index_number > ?3)) \
    ORDER BY e.parent_index, e.index_number LIMIT ?4";

const WATCHED_WORKS: &str = "SELECT w.id, parent.id, grandparent.id, ud.last_played, \
    ud.played, ud.position_ms, ud.favorite, ud.rating \
    FROM user_data ud \
    JOIN works w ON w.id = ud.target_id \
    LEFT JOIN works parent ON parent.id = w.parent_id \
    LEFT JOIN works grandparent ON grandparent.id = parent.parent_id \
    WHERE ud.user_id = ?1 AND ud.target_kind = 'work' \
        AND (ud.played = 1 OR ud.position_ms > 0 OR ud.book_progress > 0 OR ud.favorite = 1 \
            OR ud.rating IS NOT NULL)";

/// A series' latest episode activity.
struct LatestEpisode {
    episode: WorkId,
    season: i64,
    /// The last episode number the file covers (`E05-E06` is 6).
    number: i64,
    played: bool,
    at: OffsetDateTime,
}

pub(crate) async fn get(
    conn: &Connection,
    user: UserId,
    target: PlayTarget,
) -> StorageResult<UserData> {
    let (kind, id) = play_target_parts(&target);
    let mut rows = conn
        .query(
            GET,
            vec![
                Value::Blob(uuid_to_blob(user.into_uuid())),
                Value::Text(kind.to_string()),
                Value::Blob(uuid_to_blob(id)),
            ],
        )
        .await
        .map_err(map_turso)?;
    match rows.next().await.map_err(map_turso)? {
        Some(row) => Ok(row_to_user_data(&row)),
        None => Ok(UserData::default()),
    }
}

/// Returns the viewer's stored work state, omitting works with no row.
pub(crate) async fn for_works(
    conn: &Connection,
    user: UserId,
    works: &[WorkId],
) -> StorageResult<HashMap<WorkId, UserData>> {
    let mut out = HashMap::new();
    let user = Value::Blob(uuid_to_blob(user.into_uuid()));
    for chunk in works.chunks(200) {
        let ids = (2..2 + chunk.len())
            .map(|i| format!("(?{i})"))
            .collect::<Vec<_>>()
            .join(",");
        // An IN list on target_id lets Turso scan the viewer's entire history.
        let sql = format!(
            "WITH requested(id) AS (VALUES {ids}) \
             SELECT played, position_ms, play_count, rating, favorite, last_played, played_at, \
             book_locator, book_progress, playback_speed, favorited_at, hidden_at, target_id \
             FROM requested r CROSS JOIN user_data ud INDEXED BY sqlite_autoindex_user_data_1 \
             ON ud.user_id = ?1 AND ud.target_kind = 'work' AND ud.target_id = r.id"
        );
        let mut params = vec![user.clone()];
        params.extend(
            chunk
                .iter()
                .map(|id| Value::Blob(uuid_to_blob(id.into_uuid()))),
        );
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let id = row.get_value(12).map_err(map_turso)?;
            let work = WorkId::from_uuid(blob_to_uuid(col_blob(&id)?)?);
            out.insert(work, row_to_user_data(&row));
        }
    }
    Ok(out)
}

pub(crate) async fn write(
    conn: &Connection,
    user: UserId,
    target: PlayTarget,
    data: &UserData,
) -> StorageResult<()> {
    let (kind, id) = play_target_parts(&target);
    let params: Vec<Value> = vec![
        Value::Blob(uuid_to_blob(user.into_uuid())),
        Value::Text(kind.to_string()),
        Value::Blob(uuid_to_blob(id)),
        Value::Integer(data.played as i64),
        data.position_ms.map(Value::Integer).unwrap_or(Value::Null),
        Value::Integer(data.play_count as i64),
        data.rating
            .map(|r| Value::Real(r as f64))
            .unwrap_or(Value::Null),
        Value::Integer(data.favorite as i64),
        optional_dt(data.last_played)?,
        optional_dt(data.played_at)?,
        text_or_null(data.book_locator.as_deref()),
        data.book_progress.map(Value::Real).unwrap_or(Value::Null),
        data.playback_speed.map(Value::Real).unwrap_or(Value::Null),
        optional_dt(data.favorited_at.filter(|_| data.favorite))?,
        // A track already hidden keeps when it was (the upsert's COALESCE).
        optional_dt(data.hidden.then(OffsetDateTime::now_utc))?,
    ];
    conn.execute(UPSERT, params).await.map_err(map_turso)?;
    Ok(())
}

/// Record when the user last rated `target` here, or forget it with the
/// rating.
pub(crate) async fn stamp_rated(
    conn: &Connection,
    user: UserId,
    target: PlayTarget,
    at: Option<OffsetDateTime>,
) -> StorageResult<()> {
    let (kind, id) = play_target_parts(&target);
    conn.execute(
        "UPDATE user_data SET rated_at = ?4 \
         WHERE user_id = ?1 AND target_kind = ?2 AND target_id = ?3",
        vec![
            Value::Blob(uuid_to_blob(user.into_uuid())),
            Value::Text(kind.to_string()),
            Value::Blob(uuid_to_blob(id)),
            optional_dt(at)?,
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn continue_watching(
    conn: &Connection,
    user: UserId,
    active_since: OffsetDateTime,
    limit: u32,
) -> StorageResult<Vec<WorkId>> {
    let user_blob = Value::Blob(uuid_to_blob(user.into_uuid()));
    let mut entries: Vec<(WorkId, OffsetDateTime)> = Vec::new();

    let mut rows = conn
        .query(RESUMABLE_NON_EPISODES, vec![user_blob.clone()])
        .await
        .map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let id = blob_to_uuid(col_blob(&row.get_value(0).map_err(map_turso)?)?)?;
        let at = text_to_dt(col_text(&row.get_value(1).map_err(map_turso)?)?)?;
        entries.push((WorkId::from_uuid(id), at));
    }

    let latest = latest_episode_per_series(conn, &user_blob).await?;
    let next = next_episodes(conn, &user_blob, &latest).await?;
    for (series, latest) in latest {
        if !latest.played {
            entries.push((latest.episode, latest.at));
        } else if let Some(&(id, added_at)) = next.get(&series) {
            entries.push((id, latest.at.max(added_at)));
        }
    }

    entries.retain(|(_, at)| *at >= active_since);
    entries.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
    entries.truncate(limit as usize);
    Ok(entries.into_iter().map(|(id, _)| id).collect())
}

/// Returns the next unwatched episode and its added time for each finished series with a match.
async fn next_episodes(
    conn: &Connection,
    user: &Value,
    latest: &HashMap<Uuid, LatestEpisode>,
) -> StorageResult<HashMap<Uuid, (WorkId, OffsetDateTime)>> {
    let played: Vec<_> = latest
        .iter()
        .filter_map(|(&series, episode)| episode.played.then_some((series, episode)))
        .collect();
    let mut next = HashMap::with_capacity(played.len());
    for chunk in played.chunks(NEXT_EPISODE_CHUNK) {
        let values = (0..chunk.len())
            .map(|i| {
                let p = 2 + 3 * i;
                format!("(?{p},?{},?{})", p + 1, p + 2)
            })
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "WITH latest(series_id, season_number, episode_end) AS (VALUES {values}) {NEXT_EPISODE}"
        );
        let mut params = Vec::with_capacity(1 + 3 * chunk.len());
        params.push(user.clone());
        for &(series, episode) in chunk {
            params.extend([
                Value::Blob(uuid_to_blob(series)),
                Value::Integer(episode.season),
                Value::Integer(episode.number),
            ]);
        }
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let series = blob_to_uuid(col_blob(&row.get_value(0).map_err(map_turso)?)?)?;
            let id = blob_to_uuid(col_blob(&row.get_value(1).map_err(map_turso)?)?)?;
            let added_at = text_to_dt(col_text(&row.get_value(2).map_err(map_turso)?)?)?;
            next.insert(series, (WorkId::from_uuid(id), added_at));
        }
    }
    Ok(next)
}

pub(crate) async fn episodes_after(
    conn: &Connection,
    series: WorkId,
    season: i32,
    number: i32,
    limit: u32,
) -> StorageResult<Vec<WorkId>> {
    let mut rows = conn
        .query(
            EPISODES_AFTER,
            vec![
                Value::Blob(uuid_to_blob(series.into_uuid())),
                Value::Integer(season.into()),
                Value::Integer(number.into()),
                Value::Integer(limit.into()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?));
    }
    Ok(out)
}

async fn latest_episode_per_series(
    conn: &Connection,
    user: &Value,
) -> StorageResult<HashMap<Uuid, LatestEpisode>> {
    let mut rows = conn
        .query(EPISODE_ACTIVITY, vec![user.clone()])
        .await
        .map_err(map_turso)?;
    let mut latest: HashMap<Uuid, LatestEpisode> = HashMap::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let series = blob_to_uuid(col_blob(&row.get_value(1).map_err(map_turso)?)?)?;
        let number = col_int_opt(&row.get_value(3).map_err(map_turso)?)?.unwrap_or(0);
        let episode_end = col_int_opt(&row.get_value(4).map_err(map_turso)?)?;
        let candidate = LatestEpisode {
            episode: WorkId::from_uuid(blob_to_uuid(col_blob(
                &row.get_value(0).map_err(map_turso)?,
            )?)?),
            season: col_int_opt(&row.get_value(2).map_err(map_turso)?)?.unwrap_or(0),
            number: episode_end.unwrap_or(number).max(number),
            played: col_int(&row.get_value(5).map_err(map_turso)?)? != 0,
            at: text_to_dt(col_text(&row.get_value(6).map_err(map_turso)?)?)?,
        };
        // Bulk "mark watched" stamps episodes almost together; on a tie the
        // later episode is the one that was reached.
        let rank = |e: &LatestEpisode| (e.at, e.season, e.number);
        match latest.get(&series) {
            Some(current) if rank(current) >= rank(&candidate) => {}
            _ => {
                latest.insert(series, candidate);
            }
        }
    }
    Ok(latest)
}

pub(crate) async fn watched_top_level_works(
    conn: &Connection,
    user: UserId,
) -> StorageResult<Vec<WatchedWork>> {
    let mut rows = conn
        .query(
            WATCHED_WORKS,
            vec![Value::Blob(uuid_to_blob(user.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let mut watched: HashMap<Uuid, WatchedWork> = HashMap::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        // The highest ancestor present: grandparent, then parent, then self.
        let mut top = Value::Null;
        for column in [2, 1, 0] {
            top = row.get_value(column).map_err(map_turso)?;
            if !matches!(top, Value::Null) {
                break;
            }
        }
        let top = blob_to_uuid(col_blob(&top)?)?;
        let played = col_int(&row.get_value(4).map_err(map_turso)?)? != 0;
        let position_ms = col_int_opt(&row.get_value(5).map_err(map_turso)?)?;
        let favorite = col_int(&row.get_value(6).map_err(map_turso)?)? != 0;
        let rating = col_real_opt(&row.get_value(7).map_err(map_turso)?)?;
        // Only playback counts as activity. Unmarking a title stamps the row
        // too, and a favorite or rating can keep that row selected.
        let last_played = if played || position_ms.is_some_and(|position| position > 0) {
            col_text_opt(&row.get_value(3).map_err(map_turso)?)?
                .map(|text| text_to_dt(&text))
                .transpose()?
        } else {
            None
        };

        let entry = watched.entry(top).or_insert(WatchedWork {
            work: WorkId::from_uuid(top),
            last_played: OffsetDateTime::UNIX_EPOCH,
            finished: false,
            position_ms: None,
            favorite: false,
            rating: None,
        });
        if let Some(at) = last_played {
            entry.last_played = entry.last_played.max(at);
        }
        entry.finished |= played;
        entry.position_ms = entry.position_ms.max(position_ms);
        entry.favorite |= favorite;
        entry.rating = match (entry.rating, rating) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }
    let mut out = watched
        .into_values()
        .filter(|entry| entry.last_played != OffsetDateTime::UNIX_EPOCH)
        .collect::<Vec<_>>();
    out.sort_by_key(|watched| std::cmp::Reverse(watched.last_played));
    Ok(out)
}

fn play_target_parts(target: &PlayTarget) -> (&'static str, Uuid) {
    match target {
        PlayTarget::Work(id) => ("work", id.into_uuid()),
        PlayTarget::Edition(id) => ("edition", id.into_uuid()),
    }
}

fn row_to_user_data(row: &turso::Row) -> UserData {
    let played = row.get_value(0).map_err(map_turso).unwrap_or(Value::Null);
    let position = row.get_value(1).map_err(map_turso).unwrap_or(Value::Null);
    let play_count = row.get_value(2).map_err(map_turso).unwrap_or(Value::Null);
    let rating = row.get_value(3).map_err(map_turso).unwrap_or(Value::Null);
    let favorite = row.get_value(4).map_err(map_turso).unwrap_or(Value::Null);
    let last_played = row.get_value(5).map_err(map_turso).unwrap_or(Value::Null);
    let played_at = row.get_value(6).map_err(map_turso).unwrap_or(Value::Null);
    let book_locator = row.get_value(7).map_err(map_turso).unwrap_or(Value::Null);
    let book_progress = row.get_value(8).map_err(map_turso).unwrap_or(Value::Null);
    let playback_speed = row.get_value(9).map_err(map_turso).unwrap_or(Value::Null);
    let favorited_at = row.get_value(10).map_err(map_turso).unwrap_or(Value::Null);
    let hidden_at = row.get_value(11).map_err(map_turso).unwrap_or(Value::Null);
    let dt = |value: &Value| match col_text_opt(value).unwrap_or(None) {
        Some(s) => crate::convert::text_to_dt(&s).ok(),
        None => None,
    };

    UserData {
        played: col_int(&played).unwrap_or(0) != 0,
        position_ms: col_int_opt(&position).unwrap_or(None),
        play_count: col_int(&play_count).unwrap_or(0) as u32,
        rating: col_real_opt(&rating).unwrap_or(None),
        favorite: col_int(&favorite).unwrap_or(0) != 0,
        favorited_at: dt(&favorited_at),
        last_played: dt(&last_played),
        played_at: dt(&played_at),
        book_locator: col_text_opt(&book_locator).unwrap_or(None),
        book_progress: real_opt(&book_progress),
        playback_speed: real_opt(&playback_speed),
        hidden: !matches!(hidden_at, Value::Null),
    }
}

/// A REAL column at full precision, which `col_real_opt` rounds to `f32`.
fn real_opt(value: &Value) -> Option<f64> {
    match value {
        Value::Real(real) => Some(*real),
        _ => None,
    }
}

fn optional_dt(at: Option<OffsetDateTime>) -> StorageResult<Value> {
    Ok(match at {
        Some(at) => Value::Text(dt_to_text(at)?),
        None => Value::Null,
    })
}

// Total order for history paging: newest first, ties broken by target.
const HISTORY: &str = "SELECT target_kind, target_id, played, position_ms, play_count, rating, \
    favorite, last_played, played_at, book_locator, book_progress, playback_speed, hidden_at \
    FROM user_data WHERE user_id = ?1 AND last_played IS NOT NULL AND (?2 IS NULL OR last_played < ?2 \
        OR (last_played = ?2 AND (target_kind < ?3 OR (target_kind = ?3 AND target_id < ?4)))) \
    ORDER BY last_played DESC, target_kind DESC, target_id DESC LIMIT ?5";

const TIMESTAMP_LEN: usize = "2000-01-01T00:00:00.000000000Z".len();

fn encode_history_cursor(last_played: &str, kind: &str, id: Uuid) -> PageCursor {
    let tag = if kind == "edition" { 'e' } else { 'w' };
    PageCursor(format!("{last_played}{tag}{}", id.simple()))
}

fn decode_history_cursor(cursor: &PageCursor) -> StorageResult<(String, &'static str, Uuid)> {
    let invalid = || StorageError::InvalidInput("invalid play history cursor".into());
    let raw = cursor.0.as_str();
    if !raw.is_ascii() || raw.len() != TIMESTAMP_LEN + 33 {
        return Err(invalid());
    }
    let (timestamp, rest) = raw.split_at(TIMESTAMP_LEN);
    // Only the canonical rendering compares correctly against stored text.
    if text_to_dt(timestamp)
        .ok()
        .map(dt_to_text)
        .transpose()?
        .as_deref()
        != Some(timestamp)
    {
        return Err(invalid());
    }
    let kind = match &rest[..1] {
        "w" => "work",
        "e" => "edition",
        _ => return Err(invalid()),
    };
    let id = Uuid::parse_str(&rest[1..]).map_err(|_| invalid())?;
    Ok((timestamp.to_string(), kind, id))
}

pub(crate) async fn play_history(
    conn: &Connection,
    user: UserId,
    cursor: Option<PageCursor>,
    limit: u32,
) -> StorageResult<HistoryPage> {
    let limit = limit.max(1);
    let after = cursor.as_ref().map(decode_history_cursor).transpose()?;
    let (timestamp, kind, id) = match after {
        Some((timestamp, kind, id)) => (
            Value::Text(timestamp),
            Value::Text(kind.to_string()),
            Value::Blob(uuid_to_blob(id)),
        ),
        None => (Value::Null, Value::Null, Value::Null),
    };
    let mut rows = conn
        .query(
            HISTORY,
            vec![
                Value::Blob(uuid_to_blob(user.into_uuid())),
                timestamp,
                kind,
                id,
                Value::Integer(i64::from(limit) + 1),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut page = HistoryPage::default();
    let mut has_more = false;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        if page.rows.len() == limit as usize {
            has_more = true;
            break;
        }
        let kind_text = col_text(&row.get_value(0).map_err(map_turso)?)?.to_string();
        let target_kind = match kind_text.as_str() {
            "work" => PlayTargetKind::Work,
            "edition" => PlayTargetKind::Edition,
            other => return Err(backend_msg(format!("unknown play target kind {other}"))),
        };
        let target_id = blob_to_uuid(col_blob(&row.get_value(1).map_err(map_turso)?)?)?;
        let last_played_text = col_text(&row.get_value(7).map_err(map_turso)?)?.to_string();
        let last_played = text_to_dt(&last_played_text)?;
        page.rows.push(HistoryRow {
            target_kind,
            target_id,
            data: UserData {
                played: col_int(&row.get_value(2).map_err(map_turso)?)? != 0,
                position_ms: col_int_opt(&row.get_value(3).map_err(map_turso)?)?,
                play_count: u32::try_from(col_int(&row.get_value(4).map_err(map_turso)?)?)
                    .map_err(|_| backend_msg("negative play count"))?,
                rating: col_real_opt(&row.get_value(5).map_err(map_turso)?)?,
                favorite: col_int(&row.get_value(6).map_err(map_turso)?)? != 0,
                favorited_at: None,
                last_played: Some(last_played),
                played_at: col_text_opt(&row.get_value(8).map_err(map_turso)?)?
                    .map(|text| text_to_dt(&text))
                    .transpose()?,
                book_locator: col_text_opt(&row.get_value(9).map_err(map_turso)?)?,
                book_progress: real_opt(&row.get_value(10).map_err(map_turso)?),
                playback_speed: real_opt(&row.get_value(11).map_err(map_turso)?),
                hidden: col_text_opt(&row.get_value(12).map_err(map_turso)?)?.is_some(),
            },
            // Re-render so rows written before timestamp normalization
            // still yield a cursor that compares correctly.
            cursor: encode_history_cursor(&dt_to_text(last_played)?, &kind_text, target_id),
        });
    }
    if has_more {
        page.next_cursor = page.rows.last().map(|row| row.cursor.0.clone());
    }
    Ok(page)
}

const IMPORT_GET: &str = "SELECT played, position_ms, play_count, rating, favorite, last_played, \
    played_at, rated_at, played_source, rating_source, favorite_source \
    FROM user_data WHERE user_id = ?1 AND target_kind = 'work' AND target_id = ?2";

const IMPORT_WRITE: &str = "INSERT INTO user_data (\
    user_id, target_kind, target_id, played, position_ms, play_count, rating, favorite, \
    last_played, played_at, rated_at, played_source, rating_source, favorite_source\
) VALUES (?1,'work',?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13) \
ON CONFLICT(user_id, target_kind, target_id) DO UPDATE SET \
    played = excluded.played, position_ms = excluded.position_ms, \
    play_count = excluded.play_count, rating = excluded.rating, \
    favorite = excluded.favorite, last_played = excluded.last_played, \
    played_at = excluded.played_at, rated_at = excluded.rated_at, \
    played_source = excluded.played_source, rating_source = excluded.rating_source, \
    favorite_source = excluded.favorite_source";

const WORK_EXISTS: &str = "SELECT 1 FROM works WHERE id = ?1";

/// Plays of one title this close together are one viewing reported twice,
/// as a scrobble and this server's own mark are, a clock apart.
const SAME_PLAY: time::Duration = time::Duration::hours(1);

/// Every column an import reads and writes.
#[derive(Debug, Clone, Default, PartialEq)]
struct ImportRow {
    played: bool,
    position_ms: Option<i64>,
    play_count: i64,
    rating: Option<f32>,
    favorite: bool,
    last_played: Option<OffsetDateTime>,
    played_at: Option<OffsetDateTime>,
    rated_at: Option<OffsetDateTime>,
    played_source: Option<String>,
    rating_source: Option<String>,
    favorite_source: Option<String>,
}

impl ImportRow {
    /// Fold `item` in, only adding; see `Storage::import_user_state`.
    fn apply(&mut self, item: &UserStateImport, source: &str) {
        if let Some(at) = item.played_at {
            let newer = self.played_at.is_none_or(|played_at| at > played_at);
            let same_play = self.played
                && self
                    .played_at
                    .is_some_and(|played_at| (at - played_at).abs() <= SAME_PLAY);
            if !self.played || newer || same_play {
                self.played = true;
                self.played_at = Some(self.played_at.map_or(at, |played_at| played_at.max(at)));
                self.played_source = Some(source.to_string());
                // A position saved before this play belongs to a viewing it ended.
                if self.last_played.is_none_or(|last| at > last) {
                    self.last_played = Some(at);
                    self.position_ms = None;
                }
            }
            let count = i64::from(item.play_count.unwrap_or(1).max(1));
            self.play_count = self.play_count.max(count);
        }
        if let Some((rating, at)) = item.rating
            && rating.is_finite()
            && self.rated_at.is_none_or(|rated_at| at > rated_at)
        {
            self.rating = Some(rating.clamp(0.0, 10.0));
            self.rated_at = Some(at);
            self.rating_source = Some(source.to_string());
        }
        if item.favorite && !self.favorite {
            self.favorite = true;
            self.favorite_source = Some(source.to_string());
        }
    }
}

fn row_to_import_row(row: &turso::Row) -> StorageResult<ImportRow> {
    let value = |index| row.get_value(index).map_err(map_turso);
    let dt = |index| -> StorageResult<Option<OffsetDateTime>> {
        col_text_opt(&value(index)?)?
            .map(|text| text_to_dt(&text))
            .transpose()
    };
    Ok(ImportRow {
        played: col_int(&value(0)?)? != 0,
        position_ms: col_int_opt(&value(1)?)?,
        play_count: col_int(&value(2)?)?,
        rating: col_real_opt(&value(3)?)?,
        favorite: col_int(&value(4)?)? != 0,
        last_played: dt(5)?,
        played_at: dt(6)?,
        rated_at: dt(7)?,
        played_source: col_text_opt(&value(8)?)?,
        rating_source: col_text_opt(&value(9)?)?,
        favorite_source: col_text_opt(&value(10)?)?,
    })
}

fn text_or_null(value: Option<&str>) -> Value {
    value
        .map(|value| Value::Text(value.to_string()))
        .unwrap_or(Value::Null)
}

pub(crate) async fn import(
    conn: &Connection,
    user: UserId,
    source: &str,
    items: &[UserStateImport],
) -> StorageResult<Vec<WorkId>> {
    let user_blob = Value::Blob(uuid_to_blob(user.into_uuid()));
    let mut changed = Vec::new();
    for item in items {
        let work_blob = Value::Blob(uuid_to_blob(item.work.into_uuid()));
        let mut exists = conn
            .query(WORK_EXISTS, vec![work_blob.clone()])
            .await
            .map_err(map_turso)?;
        if exists.next().await.map_err(map_turso)?.is_none() {
            continue;
        }
        let mut rows = conn
            .query(IMPORT_GET, vec![user_blob.clone(), work_blob.clone()])
            .await
            .map_err(map_turso)?;
        let before = match rows.next().await.map_err(map_turso)? {
            Some(row) => row_to_import_row(&row)?,
            None => ImportRow::default(),
        };
        let mut after = before.clone();
        after.apply(item, source);
        if after == before {
            continue;
        }
        conn.execute(
            IMPORT_WRITE,
            vec![
                user_blob.clone(),
                work_blob,
                Value::Integer(i64::from(after.played)),
                after.position_ms.map(Value::Integer).unwrap_or(Value::Null),
                Value::Integer(after.play_count),
                after
                    .rating
                    .map(|rating| Value::Real(f64::from(rating)))
                    .unwrap_or(Value::Null),
                Value::Integer(i64::from(after.favorite)),
                optional_dt(after.last_played)?,
                optional_dt(after.played_at)?,
                optional_dt(after.rated_at)?,
                text_or_null(after.played_source.as_deref()),
                text_or_null(after.rating_source.as_deref()),
                text_or_null(after.favorite_source.as_deref()),
            ],
        )
        .await
        .map_err(map_turso)?;
        if !changed.contains(&item.work) {
            changed.push(item.work);
        }
    }
    Ok(changed)
}

const STATE_HISTORY: &str = "SELECT ud.target_id, ud.played, ud.played_at, ud.play_count, \
    ud.played_source, ud.rating, ud.rated_at, ud.rating_source, ud.favorite, ud.favorite_source \
    FROM user_data ud JOIN works w ON w.id = ud.target_id \
    WHERE ud.user_id = ?1 AND ud.target_kind = 'work' AND (?2 IS NULL OR ud.target_id > ?2) \
        AND (CASE WHEN ?3 IS NULL \
            THEN ud.played = 1 OR ud.rating IS NOT NULL OR ud.favorite = 1 \
            ELSE (ud.played = 1 AND ud.played_at >= ?3) \
                OR (ud.rating IS NOT NULL AND ud.rated_at >= ?3) END) \
    ORDER BY ud.target_id LIMIT ?4";

pub(crate) async fn state_history(
    conn: &Connection,
    user: UserId,
    since: Option<OffsetDateTime>,
    limit: u32,
    cursor: Option<&PageCursor>,
) -> StorageResult<Page<UserStateEntry>> {
    let limit = limit.max(1);
    let after = cursor
        .map(|cursor| {
            Uuid::try_parse(&cursor.0)
                .map_err(|_| StorageError::InvalidInput("invalid user state cursor".into()))
        })
        .transpose()?;
    let mut rows = conn
        .query(
            STATE_HISTORY,
            vec![
                Value::Blob(uuid_to_blob(user.into_uuid())),
                after
                    .map(|id| Value::Blob(uuid_to_blob(id)))
                    .unwrap_or(Value::Null),
                optional_dt(since)?,
                Value::Integer(i64::from(limit) + 1),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut items = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let value = |index| row.get_value(index).map_err(map_turso);
        let dt = |index| -> StorageResult<Option<OffsetDateTime>> {
            col_text_opt(&value(index)?)?
                .map(|text| text_to_dt(&text))
                .transpose()
        };
        items.push(UserStateEntry {
            work: WorkId::from_uuid(blob_to_uuid(col_blob(&value(0)?)?)?),
            played: col_int(&value(1)?)? != 0,
            played_at: dt(2)?,
            play_count: u32::try_from(col_int(&value(3)?)?)
                .map_err(|_| backend_msg("negative play count"))?,
            played_source: col_text_opt(&value(4)?)?,
            rating: col_real_opt(&value(5)?)?,
            rated_at: dt(6)?,
            rating_source: col_text_opt(&value(7)?)?,
            favorite: col_int(&value(8)?)? != 0,
            favorite_source: col_text_opt(&value(9)?)?,
        });
    }
    let next_cursor = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items
            .last()
            .map(|entry| PageCursor(entry.work.into_uuid().simple().to_string()))
    } else {
        None
    };
    Ok(Page { items, next_cursor })
}

const LINKED_USERS: &str = "SELECT DISTINCT user_id FROM user_plugin_secrets WHERE plugin_id = ?1";

pub(crate) async fn linked_users(conn: &Connection, plugin_id: &str) -> StorageResult<Vec<UserId>> {
    let mut rows = conn
        .query(LINKED_USERS, vec![Value::Text(plugin_id.to_string())])
        .await
        .map_err(map_turso)?;
    let mut users = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        users.push(UserId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?));
    }
    Ok(users)
}

pub(crate) async fn subtitle_offsets(
    conn: &Connection,
    user: UserId,
    media: MediaFileId,
) -> StorageResult<HashMap<String, i64>> {
    let mut rows = conn
        .query(
            "SELECT track_key, offset_ms FROM subtitle_offsets \
             WHERE user_id = ?1 AND media_file_id = ?2",
            vec![
                Value::Blob(uuid_to_blob(user.into_uuid())),
                Value::Blob(uuid_to_blob(media.into_uuid())),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut offsets = HashMap::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let key = row.get_value(0).map_err(map_turso)?;
        let offset = row.get_value(1).map_err(map_turso)?;
        offsets.insert(col_text(&key)?.to_string(), col_int(&offset)?);
    }
    Ok(offsets)
}

pub(crate) async fn set_subtitle_offset(
    conn: &Connection,
    user: UserId,
    media: MediaFileId,
    track_key: &str,
    offset_ms: i64,
) -> StorageResult<()> {
    let media = Value::Blob(uuid_to_blob(media.into_uuid()));
    // Concurrent writers never overlap the serial deletes of media files, so
    // a file seen here outlives this write.
    let mut exists = conn
        .query(
            "SELECT 1 FROM media_files WHERE id = ?1",
            vec![media.clone()],
        )
        .await
        .map_err(map_turso)?;
    if exists.next().await.map_err(map_turso)?.is_none() {
        return Err(StorageError::NotFound);
    }
    let mut params = vec![
        Value::Blob(uuid_to_blob(user.into_uuid())),
        media,
        Value::Text(track_key.to_string()),
    ];
    if offset_ms == 0 {
        conn.execute(
            "DELETE FROM subtitle_offsets \
             WHERE user_id = ?1 AND media_file_id = ?2 AND track_key = ?3",
            params,
        )
        .await
        .map_err(map_turso)?;
    } else {
        params.push(Value::Integer(offset_ms));
        conn.execute(
            "INSERT INTO subtitle_offsets (user_id, media_file_id, track_key, offset_ms) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(user_id, media_file_id, track_key) \
             DO UPDATE SET offset_ms = excluded.offset_ms",
            params,
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

/// `user`'s hidden tracks ("Don't play this"), the latest hidden first.
pub(crate) async fn hidden_tracks(conn: &Connection, user: UserId) -> StorageResult<Vec<WorkId>> {
    let mut rows = conn
        .query(
            "SELECT target_id FROM user_data INDEXED BY user_data_hidden \
             WHERE user_id = ?1 AND hidden_at IS NOT NULL AND target_kind = 'work' \
             ORDER BY hidden_at DESC",
            vec![Value::Blob(uuid_to_blob(user.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use noflex_core::UserRole;
    use noflex_storage::{Storage, domain::User};
    use time::{OffsetDateTime, macros::datetime};

    use super::*;
    use crate::TursoStore;

    #[tokio::test]
    async fn history_pages_through_last_played_ties() {
        let store = TursoStore::open_temp().await.unwrap();
        store.migrate().await.unwrap();
        let user = User {
            id: UserId::new(),
            username: "ties".into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: false,
            role: UserRole::User,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        };
        store.upsert_user(&user).await.unwrap();
        let tie = dt_to_text(datetime!(2030-01-01 00:00 UTC)).unwrap();
        let older = dt_to_text(datetime!(2029-12-31 00:00 UTC)).unwrap();
        let mut expected = Vec::new();
        {
            let writer = store.writers.acquire().await.unwrap();
            for (index, kind) in ["work", "edition", "work", "edition", "work"]
                .into_iter()
                .enumerate()
            {
                let id = Uuid::now_v7();
                let last_played = if index < 4 { &tie } else { &older };
                writer
                    .execute(
                        "INSERT INTO user_data (user_id, target_kind, target_id, played, \
                         play_count, favorite, last_played) VALUES (?1, ?2, ?3, 1, 1, 0, ?4)",
                        vec![
                            Value::Blob(uuid_to_blob(user.id.into_uuid())),
                            Value::Text(kind.into()),
                            Value::Blob(uuid_to_blob(id)),
                            Value::Text(last_played.clone()),
                        ],
                    )
                    .await
                    .unwrap();
                expected.push((index < 4, kind, id));
            }
        }
        // Newest first; ties by target_kind then target_id, descending.
        expected.sort_by(|a, b| b.cmp(a));
        let expected: Vec<_> = expected.into_iter().map(|(_, _, id)| id).collect();

        for limit in 1..=3 {
            let mut seen = Vec::new();
            let mut cursor = None;
            loop {
                let page = store
                    .list_play_history(user.id, cursor, limit)
                    .await
                    .unwrap();
                seen.extend(page.rows.iter().map(|row| row.target_id));
                match page.next_cursor {
                    Some(next) => cursor = Some(PageCursor(next)),
                    None => break,
                }
            }
            assert_eq!(seen, expected, "limit {limit}");
        }
    }
}
