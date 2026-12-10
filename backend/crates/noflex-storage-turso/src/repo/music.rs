// SPDX-License-Identifier: AGPL-3.0-only
//
// `music_albums`, `music_tracks` and `music_track_artists`: the subtype rows
// of a music library's works, and `track_online_lyrics`.

use std::collections::HashMap;

use noflex_core::{UserId, WorkId, providers::TextSource};
use noflex_storage::{
    domain::Work,
    error::{StorageError, StorageResult},
    music::{
        AlbumType, CreditRole, Listened, MusicAlbum, MusicTrack, OnlineLyrics, ReplayGainTags,
        TrackArtist,
    },
};
use turso::{Connection, Value};

use crate::{
    convert::{
        blob_to_uuid, col_blob, col_int, col_int_opt, col_text, col_text_opt, dt_to_text,
        text_to_dt, uuid_to_blob,
    },
    error::{backend_msg, map_turso},
};

/// A type the tags don't give leaves a provider's in place.
const SET_ALBUM: &str = "INSERT INTO music_albums (\
    work_id, artist_credit, album_type, compilation, original_year, label, catalog_number, \
    album_type_source\
) VALUES (?1,?2,?3,?4,?5,?6,?7,?8) \
ON CONFLICT(work_id) DO UPDATE SET \
    artist_credit = excluded.artist_credit, \
    album_type = CASE WHEN excluded.album_type_source IS NULL \
        AND music_albums.album_type_source = 'provider' \
        THEN music_albums.album_type ELSE excluded.album_type END, \
    album_type_source = CASE WHEN excluded.album_type_source IS NULL \
        AND music_albums.album_type_source = 'provider' \
        THEN 'provider' ELSE excluded.album_type_source END, \
    compilation = excluded.compilation, \
    original_year = excluded.original_year, \
    label = excluded.label, \
    catalog_number = excluded.catalog_number";

const SET_TRACK: &str = "INSERT INTO music_tracks (\
    work_id, artist_credit, disc_total, track_total, composer, isrc, bpm, musical_key, \
    rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak, has_lyrics\
) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13) \
ON CONFLICT(work_id) DO UPDATE SET \
    artist_credit = excluded.artist_credit, \
    disc_total = excluded.disc_total, \
    track_total = excluded.track_total, \
    composer = excluded.composer, \
    isrc = excluded.isrc, \
    bpm = excluded.bpm, \
    musical_key = excluded.musical_key, \
    rg_track_gain = excluded.rg_track_gain, \
    rg_track_peak = excluded.rg_track_peak, \
    rg_album_gain = excluded.rg_album_gain, \
    rg_album_peak = excluded.rg_album_peak, \
    has_lyrics = excluded.has_lyrics";

fn ids_in(column: &str, ids: &[WorkId]) -> (String, Vec<Value>) {
    let placeholders = (1..=ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(",");
    let params = ids
        .iter()
        .map(|id| Value::Blob(uuid_to_blob(id.into_uuid())))
        .collect();
    (format!("{column} IN ({placeholders})"), params)
}

fn work_id(value: &Value) -> StorageResult<WorkId> {
    Ok(WorkId::from_uuid(blob_to_uuid(col_blob(value)?)?))
}

fn real_opt(value: &Value) -> Option<f64> {
    match value {
        Value::Real(r) => Some(*r),
        Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

fn opt_real(value: Option<f64>) -> Value {
    value
        .filter(|v| v.is_finite())
        .map_or(Value::Null, Value::Real)
}

fn opt_text(value: Option<&str>) -> Value {
    value.map_or(Value::Null, |t| Value::Text(t.to_string()))
}

fn opt_int(value: Option<impl Into<i64>>) -> Value {
    value.map_or(Value::Null, |v| Value::Integer(v.into()))
}

fn u32_opt(value: &Value) -> StorageResult<Option<u32>> {
    Ok(col_int_opt(value)?.and_then(|v| u32::try_from(v).ok()))
}

pub(crate) async fn albums(
    conn: &Connection,
    ids: &[WorkId],
) -> StorageResult<HashMap<WorkId, MusicAlbum>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let (filter, params) = ids_in("work_id", ids);
    let sql = format!(
        "SELECT work_id, artist_credit, album_type, compilation, original_year, label, \
         catalog_number, album_type_source FROM music_albums WHERE {filter}"
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = HashMap::with_capacity(ids.len());
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        out.insert(
            work_id(&get(0)?)?,
            MusicAlbum {
                artist_credit: col_text(&get(1)?)?.to_string(),
                album_type: AlbumType::parse(col_text(&get(2)?)?),
                compilation: col_int(&get(3)?)? != 0,
                original_year: col_int_opt(&get(4)?)?.and_then(|y| i32::try_from(y).ok()),
                label: col_text_opt(&get(5)?)?,
                catalog_number: col_text_opt(&get(6)?)?,
                album_type_tagged: col_text_opt(&get(7)?)?.as_deref() == Some("file"),
                ..Default::default()
            },
        );
    }
    Ok(out)
}

pub(crate) async fn tracks(
    conn: &Connection,
    ids: &[WorkId],
) -> StorageResult<HashMap<WorkId, MusicTrack>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let (filter, params) = ids_in("work_id", ids);
    let sql = format!(
        "SELECT work_id, artist_credit, disc_total, track_total, composer, isrc, bpm, \
         musical_key, rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak, has_lyrics \
         FROM music_tracks WHERE {filter}"
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = HashMap::with_capacity(ids.len());
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        let id = work_id(&get(0)?)?;
        out.insert(
            id,
            MusicTrack {
                work_id: id,
                artist_credit: col_text(&get(1)?)?.to_string(),
                disc_total: u32_opt(&get(2)?)?,
                track_total: u32_opt(&get(3)?)?,
                composer: col_text_opt(&get(4)?)?,
                isrc: col_text_opt(&get(5)?)?,
                bpm: real_opt(&get(6)?),
                musical_key: col_text_opt(&get(7)?)?,
                replay_gain: ReplayGainTags {
                    track_gain_db: real_opt(&get(8)?),
                    track_peak: real_opt(&get(9)?),
                    album_gain_db: real_opt(&get(10)?),
                    album_peak: real_opt(&get(11)?),
                },
                has_lyrics: col_int(&get(12)?)? != 0,
            },
        );
    }
    // Lyrics found online count too; read apart, as a subquery per row would
    // scan.
    let (filter, params) = ids_in("work_id", ids);
    let sql =
        format!("SELECT work_id FROM track_online_lyrics WHERE {filter} AND text IS NOT NULL");
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let id = work_id(&row.get_value(0).map_err(map_turso)?)?;
        if let Some(track) = out.get_mut(&id) {
            track.has_lyrics = true;
        }
    }
    Ok(out)
}

const ONLINE_LYRICS: &str = "SELECT provider, text, synced, instrumental, source_name, \
    source_url, license, license_url, fetched_at, retry_at \
    FROM track_online_lyrics WHERE work_id = ?1";

pub(crate) async fn online_lyrics(
    conn: &Connection,
    track: WorkId,
) -> StorageResult<Option<OnlineLyrics>> {
    let mut rows = conn
        .query(
            ONLINE_LYRICS,
            [Value::Blob(uuid_to_blob(track.into_uuid()))],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(None);
    };
    let get = |i| row.get_value(i).map_err(map_turso);
    let source = col_text_opt(&get(4)?)?.map(|name| -> StorageResult<TextSource> {
        Ok(TextSource {
            name,
            url: col_text_opt(&get(5)?)?,
            license: col_text_opt(&get(6)?)?,
            license_url: col_text_opt(&get(7)?)?,
        })
    });
    Ok(Some(OnlineLyrics {
        work_id: track,
        provider: col_text_opt(&get(0)?)?,
        text: col_text_opt(&get(1)?)?,
        synced: col_int(&get(2)?)? != 0,
        instrumental: col_int(&get(3)?)? != 0,
        source: source.transpose()?,
        fetched_at: text_to_dt(col_text(&get(8)?)?)?,
        retry_at: col_text_opt(&get(9)?)?
            .map(|t| text_to_dt(&t))
            .transpose()?,
    }))
}

pub(crate) async fn record_online_lyrics(
    conn: &Connection,
    lyrics: &OnlineLyrics,
) -> StorageResult<()> {
    let id = uuid_to_blob(lyrics.work_id.into_uuid());
    let mut rows = conn
        .query(
            "SELECT 1 FROM works WHERE id = ?1",
            [Value::Blob(id.clone())],
        )
        .await
        .map_err(map_turso)?;
    if rows.next().await.map_err(map_turso)?.is_none() {
        return Err(StorageError::NotFound);
    }
    drop(rows);
    let text = |v: Option<&str>| v.map_or(Value::Null, |v| Value::Text(v.to_string()));
    let source = lyrics.source.as_ref();
    conn.execute(
        "INSERT INTO track_online_lyrics (work_id, provider, text, synced, instrumental, \
         source_name, source_url, license, license_url, fetched_at, retry_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
         ON CONFLICT(work_id) DO UPDATE SET provider = excluded.provider, \
         text = excluded.text, synced = excluded.synced, instrumental = excluded.instrumental, \
         source_name = excluded.source_name, source_url = excluded.source_url, \
         license = excluded.license, license_url = excluded.license_url, \
         fetched_at = excluded.fetched_at, retry_at = excluded.retry_at",
        vec![
            Value::Blob(id),
            text(lyrics.provider.as_deref()),
            text(lyrics.text.as_deref()),
            Value::Integer(lyrics.synced.into()),
            Value::Integer(lyrics.instrumental.into()),
            text(source.map(|s| s.name.as_str())),
            text(source.and_then(|s| s.url.as_deref())),
            text(source.and_then(|s| s.license.as_deref())),
            text(source.and_then(|s| s.license_url.as_deref())),
            Value::Text(dt_to_text(lyrics.fetched_at)?),
            match lyrics.retry_at {
                Some(at) => Value::Text(dt_to_text(at)?),
                None => Value::Null,
            },
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn track_artists(
    conn: &Connection,
    ids: &[WorkId],
) -> StorageResult<HashMap<WorkId, Vec<TrackArtist>>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let (filter, params) = ids_in("track_id", ids);
    let sql = format!(
        "SELECT track_id, artist_id, role FROM music_track_artists WHERE {filter} \
         ORDER BY track_id, position"
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out: HashMap<WorkId, Vec<TrackArtist>> = HashMap::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        out.entry(work_id(&get(0)?)?)
            .or_default()
            .push(TrackArtist {
                artist: work_id(&get(1)?)?,
                role: CreditRole::parse(col_text(&get(2)?)?),
            });
    }
    Ok(out)
}

pub(crate) async fn set_album(
    conn: &Connection,
    album: WorkId,
    info: &MusicAlbum,
) -> StorageResult<()> {
    conn.execute(
        SET_ALBUM,
        vec![
            Value::Blob(uuid_to_blob(album.into_uuid())),
            Value::Text(info.artist_credit.clone()),
            Value::Text(info.album_type.as_str().to_string()),
            Value::Integer(info.compilation.into()),
            opt_int(info.original_year),
            opt_text(info.label.as_deref()),
            opt_text(info.catalog_number.as_deref()),
            opt_text(info.album_type_tagged.then_some("file")),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

pub(crate) async fn set_provider_album_type(
    conn: &Connection,
    album: WorkId,
    album_type: AlbumType,
) -> StorageResult<bool> {
    let changed = conn
        .execute(
            "UPDATE music_albums SET album_type = ?2, album_type_source = 'provider' \
             WHERE work_id = ?1 AND (album_type_source IS NULL OR album_type_source = 'provider')",
            vec![
                Value::Blob(uuid_to_blob(album.into_uuid())),
                Value::Text(album_type.as_str().to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    Ok(changed > 0)
}

/// Writes `track`'s row and credits, then deletes the artists it stopped
/// crediting that nothing else holds. Returns those deleted.
pub(crate) async fn set_track(
    conn: &Connection,
    track: &MusicTrack,
    artists: &[TrackArtist],
) -> StorageResult<Vec<WorkId>> {
    let id = uuid_to_blob(track.work_id.into_uuid());
    let rg = &track.replay_gain;
    conn.execute(
        SET_TRACK,
        vec![
            Value::Blob(id.clone()),
            Value::Text(track.artist_credit.clone()),
            opt_int(track.disc_total),
            opt_int(track.track_total),
            opt_text(track.composer.as_deref()),
            opt_text(track.isrc.as_deref()),
            opt_real(track.bpm),
            opt_text(track.musical_key.as_deref()),
            opt_real(rg.track_gain_db),
            opt_real(rg.track_peak),
            opt_real(rg.album_gain_db),
            opt_real(rg.album_peak),
            Value::Integer(track.has_lyrics.into()),
        ],
    )
    .await
    .map_err(map_turso)?;

    let before = credited_artists(conn, &id).await?;
    conn.execute(
        "DELETE FROM music_track_artists WHERE track_id = ?1",
        vec![Value::Blob(id.clone())],
    )
    .await
    .map_err(map_turso)?;
    let mut seen = Vec::with_capacity(artists.len());
    for credit in artists {
        // One artist credited twice ("A & A") keeps their first role.
        if seen.contains(&credit.artist) {
            continue;
        }
        seen.push(credit.artist);
        conn.execute(
            "INSERT INTO music_track_artists (track_id, position, artist_id, role) \
             VALUES (?1, ?2, ?3, ?4)",
            vec![
                Value::Blob(id.clone()),
                Value::Integer(i64::try_from(seen.len() - 1).unwrap_or(i64::MAX)),
                Value::Blob(uuid_to_blob(credit.artist.into_uuid())),
                Value::Text(credit.role.as_str().to_string()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }

    let mut removed = Vec::new();
    for artist in before {
        let artist_id = WorkId::from_uuid(blob_to_uuid(&artist)?);
        if seen.contains(&artist_id) {
            continue;
        }
        removed.extend(crate::repo::media_files::prune_upwards(conn, artist).await?);
    }
    Ok(removed)
}

/// The artists `track` credits, as blobs, in credit order.
pub(crate) async fn credited_artists(
    conn: &Connection,
    track: &[u8],
) -> StorageResult<Vec<Vec<u8>>> {
    let mut rows = conn
        .query(
            "SELECT artist_id FROM music_track_artists WHERE track_id = ?1 ORDER BY position",
            vec![Value::Blob(track.to_vec())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        match row.get_value(0).map_err(map_turso)? {
            Value::Blob(id) => out.push(id),
            _ => return Err(backend_msg("music_track_artists.artist_id is not a blob")),
        }
    }
    Ok(out)
}

/// Visible albums with a track crediting `artist` under another album
/// artist, newest first.
pub(crate) async fn appearances(
    conn: &Connection,
    artist: WorkId,
    user: UserId,
    limit: u32,
) -> StorageResult<Vec<Work>> {
    let artist = Value::Blob(uuid_to_blob(artist.into_uuid()));
    let mut clauses = vec![
        "kind = 'album'".to_string(),
        "id IN (SELECT t.parent_id FROM music_track_artists a \
         JOIN works t ON t.id = a.track_id WHERE a.artist_id = ?1)"
            .to_string(),
        "(parent_id IS NULL OR parent_id != ?1)".to_string(),
    ];
    let mut params = vec![artist];
    crate::repo::list_works::push_access_filter(&mut clauses, &mut params, user);
    let sql = format!(
        "{} WHERE {} ORDER BY year DESC, id DESC LIMIT {}",
        crate::repo::list_works::SELECT_BASE,
        clauses.join(" AND "),
        limit.max(1)
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(crate::repo::works::row_to_work(&row)?);
    }
    Ok(out)
}

/// How many of an artist's tracks are ranked at most: past a few hundred,
/// "top tracks" is a catalog, not a highlight.
const TOP_TRACK_CANDIDATES: u32 = 2000;

/// Visible tracks of `artist`'s albums or crediting them, most played by
/// everyone first. Plays are summed in a grouped read of their own and
/// merged here, as a correlated count per row would scan per track.
pub(crate) async fn top_tracks(
    conn: &Connection,
    artist: WorkId,
    user: UserId,
    limit: u32,
) -> StorageResult<Vec<Work>> {
    let artist = Value::Blob(uuid_to_blob(artist.into_uuid()));
    let mut clauses = vec![
        "kind = 'track'".to_string(),
        "(root_id = ?1 OR id IN (SELECT track_id FROM music_track_artists \
         WHERE artist_id = ?1))"
            .to_string(),
    ];
    let mut params = vec![artist];
    crate::repo::list_works::push_access_filter(&mut clauses, &mut params, user);
    let sql = format!(
        "{} WHERE {} LIMIT {TOP_TRACK_CANDIDATES}",
        crate::repo::list_works::SELECT_BASE,
        clauses.join(" AND "),
    );
    let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
    let mut tracks = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        tracks.push(crate::repo::works::row_to_work(&row)?);
    }
    if tracks.is_empty() {
        return Ok(tracks);
    }
    let ids: Vec<WorkId> = tracks.iter().map(|t| t.id).collect();
    let plays = play_counts(conn, &ids).await?;
    tracks.sort_by(|a, b| {
        let count = |w: &Work| plays.get(&w.id).copied().unwrap_or(0);
        count(b)
            .cmp(&count(a))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    tracks.truncate(limit as usize);
    Ok(tracks)
}

/// Everyone's plays of each of `works`, summed in one grouped read.
pub(crate) async fn play_counts(
    conn: &Connection,
    works: &[WorkId],
) -> StorageResult<HashMap<WorkId, u64>> {
    let mut plays = HashMap::new();
    // Bounded so one statement's parameters stay well inside the engine's limit.
    for chunk in works.chunks(500) {
        let (filter, params) = ids_in("target_id", chunk);
        let sql = format!(
            "SELECT target_id, sum(play_count) FROM user_data \
             WHERE target_kind = 'work' AND {filter} GROUP BY target_id"
        );
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let get = |i| row.get_value(i).map_err(map_turso);
            let count = col_int_opt(&get(1)?)?.unwrap_or(0);
            if count > 0 {
                plays.insert(work_id(&get(0)?)?, u64::try_from(count).unwrap_or(0));
            }
        }
    }
    Ok(plays)
}

/// A listener's tracks in a window, most played first. Grouped in SQL over
/// `play_sessions_user_started`, which bounds the read to their window.
pub(crate) async fn listened(
    conn: &Connection,
    user: UserId,
    from: time::OffsetDateTime,
    to: time::OffsetDateTime,
    limit: u32,
) -> StorageResult<Vec<Listened>> {
    let mut rows = conn
        .query(
            "SELECT ps.work_id, count(*) AS plays, sum(ps.watched_ms) AS listened \
             FROM play_sessions ps JOIN works w ON w.id = ps.work_id \
             WHERE ps.user_id = ?1 AND ps.started_at >= ?2 AND ps.started_at < ?3 \
               AND w.kind = 'track' \
             GROUP BY ps.work_id ORDER BY plays DESC, listened DESC LIMIT ?4",
            vec![
                Value::Blob(uuid_to_blob(user.into_uuid())),
                Value::Text(crate::convert::dt_to_text(from)?),
                Value::Text(crate::convert::dt_to_text(to)?),
                Value::Integer(limit.into()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        out.push(Listened {
            track: work_id(&get(0)?)?,
            plays: u32::try_from(col_int(&get(1)?)?).unwrap_or(u32::MAX),
            listened_ms: col_int_opt(&get(2)?)?.unwrap_or(0),
        });
    }
    Ok(out)
}

/// Log `user`'s listen of `target` when it's a track (or an edition of
/// one); anything else that plays to its end isn't music's to keep.
pub(crate) async fn log_listen(
    conn: &Connection,
    user: UserId,
    target: noflex_core::PlayTarget,
    at: time::OffsetDateTime,
    listened_ms: i64,
) -> StorageResult<()> {
    let (sql, id) = match target {
        noflex_core::PlayTarget::Work(work) => (
            "SELECT id FROM works WHERE id = ?1 AND kind = 'track'",
            work.into_uuid(),
        ),
        noflex_core::PlayTarget::Edition(edition) => (
            "SELECT w.id FROM editions e JOIN works w ON w.id = e.work_id \
             WHERE e.id = ?1 AND w.kind = 'track'",
            edition.into_uuid(),
        ),
    };
    let mut rows = conn
        .query(sql, vec![Value::Blob(uuid_to_blob(id))])
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(());
    };
    let track = row.get_value(0).map_err(map_turso)?;
    drop(rows);
    conn.execute(
        "INSERT INTO music_listens (id, user_id, track_id, listened_at, listened_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        vec![
            Value::Blob(uuid_to_blob(uuid::Uuid::now_v7())),
            Value::Blob(uuid_to_blob(user.into_uuid())),
            track,
            Value::Text(crate::convert::dt_to_text(at)?),
            Value::Integer(listened_ms.max(0)),
        ],
    )
    .await
    .map_err(map_turso)?;
    Ok(())
}

/// The window's bounds as `music_listens` filters, from `?2` on.
fn window_params(
    user: UserId,
    from: Option<time::OffsetDateTime>,
    to: time::OffsetDateTime,
) -> StorageResult<Vec<Value>> {
    Ok(vec![
        Value::Blob(uuid_to_blob(user.into_uuid())),
        Value::Text(match from {
            Some(from) => crate::convert::dt_to_text(from)?,
            None => String::new(),
        }),
        Value::Text(crate::convert::dt_to_text(to)?),
    ])
}

/// `music_listens` in a window: `l` for `user` from `?2` until before `?3`.
const IN_WINDOW: &str = "l.user_id = ?1 AND l.listened_at >= ?2 AND l.listened_at < ?3";

pub(crate) async fn listens(
    conn: &Connection,
    user: UserId,
    from: Option<time::OffsetDateTime>,
    to: time::OffsetDateTime,
) -> StorageResult<Vec<noflex_storage::music::MusicListen>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT l.track_id, l.listened_at, l.listened_ms FROM music_listens l \
                 WHERE {IN_WINDOW} ORDER BY l.listened_at"
            ),
            window_params(user, from, to)?,
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        out.push(noflex_storage::music::MusicListen {
            track: work_id(&get(0)?)?,
            listened_at: crate::convert::text_to_dt(col_text(&get(1)?)?)?,
            listened_ms: col_int(&get(2)?)?,
        });
    }
    Ok(out)
}

/// Each `key` the grouped `sql` reads (key, listens, listened ms), in order.
async fn counted<K>(
    conn: &Connection,
    sql: &str,
    params: Vec<Value>,
    key: impl Fn(&Value) -> StorageResult<K>,
) -> StorageResult<Vec<noflex_storage::music::ListenCount<K>>> {
    let mut rows = conn.query(sql, params).await.map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        out.push(noflex_storage::music::ListenCount {
            key: key(&get(0)?)?,
            listens: u32::try_from(col_int(&get(1)?)?).unwrap_or(u32::MAX),
            listened_ms: col_int_opt(&get(2)?)?.unwrap_or(0),
        });
    }
    Ok(out)
}

pub(crate) async fn listening_tops(
    conn: &Connection,
    user: UserId,
    from: Option<time::OffsetDateTime>,
    to: time::OffsetDateTime,
    top: u32,
) -> StorageResult<noflex_storage::music::ListeningTops> {
    let params = || -> StorageResult<Vec<Value>> {
        let mut params = window_params(user, from, to)?;
        params.push(Value::Integer(top.into()));
        Ok(params)
    };
    const ORDER: &str = "ORDER BY 2 DESC, 3 DESC, 1 LIMIT ?4";
    let tracks = counted(
        conn,
        &format!(
            "SELECT l.track_id, count(*), sum(l.listened_ms) FROM music_listens l \
             WHERE {IN_WINDOW} GROUP BY l.track_id {ORDER}"
        ),
        params()?,
        work_id,
    )
    .await?;
    let albums = counted(
        conn,
        &format!(
            "SELECT w.parent_id, count(*), sum(l.listened_ms) FROM music_listens l \
             JOIN works w ON w.id = l.track_id \
             WHERE {IN_WINDOW} AND w.parent_id IS NOT NULL GROUP BY w.parent_id {ORDER}"
        ),
        params()?,
        work_id,
    )
    .await?;
    let artists = counted(
        conn,
        &format!(
            "SELECT a.artist_id, count(*), sum(l.listened_ms) FROM music_listens l \
             JOIN music_track_artists a ON a.track_id = l.track_id \
               AND a.position = (SELECT min(position) FROM music_track_artists \
                                 WHERE track_id = l.track_id) \
             WHERE {IN_WINDOW} GROUP BY a.artist_id {ORDER}"
        ),
        params()?,
        work_id,
    )
    .await?;
    // A genre on both the track and its album still counts the listen once.
    let genres = counted(
        conn,
        &format!(
            "SELECT g.tag_id, count(*), sum(g.ms) FROM ( \
                SELECT DISTINCT l.id AS lid, ta.tag_id AS tag_id, l.listened_ms AS ms \
                FROM music_listens l JOIN works w ON w.id = l.track_id \
                JOIN tag_assignments ta ON ta.target_kind = 'work' \
                  AND ta.target_id IN (l.track_id, w.parent_id) \
                JOIN tags t ON t.id = ta.tag_id AND t.namespace = 'genre' \
                WHERE {IN_WINDOW}) g \
             GROUP BY g.tag_id {ORDER}"
        ),
        params()?,
        |v| Ok(noflex_core::TagId::from_uuid(blob_to_uuid(col_blob(v)?)?)),
    )
    .await?;
    Ok(noflex_storage::music::ListeningTops {
        tracks,
        albums,
        artists,
        genres,
    })
}

/// Every music analysis's progress in one pass over the track files: one
/// grouped read, so a library of any size costs one scan of its tracks.
pub(crate) async fn analysis_counts(
    conn: &Connection,
) -> StorageResult<noflex_storage::music::MusicAnalysisCounts> {
    let mut rows = conn
        .query(
            "SELECT count(DISTINCT t.work_id), count(m.id), \
                count(l.file_id), count(v.file_id) \
             FROM music_tracks t \
             JOIN editions e ON e.work_id = t.work_id \
             JOIN media_files m ON m.edition_id = e.id \
             LEFT JOIN media_loudness l ON l.file_id = m.id \
                AND l.size_bytes = m.size_bytes AND l.mtime = m.mtime \
                AND l.value_json IS NOT NULL \
             LEFT JOIN media_waveforms v ON v.file_id = m.id \
                AND v.size_bytes = m.size_bytes AND v.mtime = m.mtime \
                AND v.peaks IS NOT NULL",
            (),
        )
        .await
        .map_err(map_turso)?;
    let mut counts = noflex_storage::music::MusicAnalysisCounts::default();
    if let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| -> StorageResult<u64> {
            Ok(u64::try_from(col_int(&row.get_value(i).map_err(map_turso)?)?).unwrap_or(0))
        };
        counts.tracks = get(0)?;
        counts.track_files = get(1)?;
        counts.loudness_measured = get(2)?;
        counts.waveforms_read = get(3)?;
    }
    drop(rows);
    let mut rows = conn
        .query(
            "SELECT count(*) FROM music_sonic s JOIN media_files m ON m.id = s.file_id \
             WHERE s.heard = 1 AND s.size_bytes = m.size_bytes AND s.mtime = m.mtime",
            (),
        )
        .await
        .map_err(map_turso)?;
    if let Some(row) = rows.next().await.map_err(map_turso)? {
        counts.sonic_analysed =
            u64::try_from(col_int(&row.get_value(0).map_err(map_turso)?)?).unwrap_or(0);
    }
    Ok(counts)
}

pub(crate) async fn library_contents(
    conn: &Connection,
    libraries: &[noflex_core::LibraryId],
) -> StorageResult<Vec<noflex_storage::music::LibraryContents>> {
    if libraries.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = (1..=libraries.len())
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut rows = conn
        .query(
            &format!(
                "SELECT library_id, sum(kind = 'track'), max(updated_at) FROM works \
                 WHERE library_id IN ({placeholders}) GROUP BY library_id"
            ),
            libraries
                .iter()
                .map(|id| Value::Blob(uuid_to_blob(id.into_uuid())))
                .collect::<Vec<_>>(),
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        let get = |i| row.get_value(i).map_err(map_turso);
        out.push(noflex_storage::music::LibraryContents {
            library: noflex_core::LibraryId::from_uuid(blob_to_uuid(col_blob(&get(0)?)?)?),
            tracks: u64::try_from(col_int_opt(&get(1)?)?.unwrap_or(0)).unwrap_or(0),
            changed_at: col_text_opt(&get(2)?)?
                .map(|t| crate::convert::text_to_dt(&t))
                .transpose()?,
        });
    }
    Ok(out)
}
