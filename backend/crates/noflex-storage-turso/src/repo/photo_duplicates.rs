// SPDX-License-Identifier: AGPL-3.0-only

//! Look-alike pairs, found as each photo's analysis is recorded so that
//! listing duplicates reads pairs rather than every hash and vector.
//!
//! A photo is paired by picture when its perceptual hash is recorded,
//! against the photos sharing a byte of it, and by moment when its semantic
//! vector is or its time changes, against the photos taken within
//! [`DUPLICATE_MOMENT`] of it. Pairs are kept whatever becomes of either
//! photo and filtered as they're read, so a photo back from the trash or the
//! Locked Folder has its pairs back; they go with either photo's work.

use std::collections::HashSet;

use noflex_core::{LibraryId, WorkId};
use noflex_storage::{
    error::StorageResult,
    photo_intelligence::{
        DUPLICATE_COSINE, DUPLICATE_HASH_BITS, DUPLICATE_MOMENT, DuplicatePair,
        PHOTO_EMBEDDING_TARGET,
    },
};
use turso::{Connection, Value};

use super::photos::id;
use crate::{
    convert::{blob_to_uuid, col_blob, col_int, col_text, dt_to_text, text_to_dt},
    error::map_turso,
};

/// Which pair column a pass decides.
#[derive(Clone, Copy)]
enum Alike {
    Picture,
    Moment,
}

impl Alike {
    fn column(self) -> &'static str {
        match self {
            Self::Picture => "same_picture",
            Self::Moment => "same_moment",
        }
    }
}

/// A photo listed where its duplicates are: neither trashed nor locked, nor
/// a burst's frame behind its cover, read as `alias`.
fn listed(alias: &str) -> String {
    format!(
        "{alias}.trashed_at IS NULL AND {alias}.locked = 0 AND NOT EXISTS \
         (SELECT 1 FROM works w WHERE w.id = {alias}.work_id AND w.parent_id IS NOT NULL)"
    )
}

fn work_at(row: &turso::Row, index: usize) -> StorageResult<WorkId> {
    Ok(WorkId::from_uuid(blob_to_uuid(col_blob(
        &row.get_value(index).map_err(map_turso)?,
    )?)?))
}

/// The eight bands `hash` is filed under.
fn bands(hash: u64) -> [i64; 8] {
    std::array::from_fn(|byte| byte as i64 * 256 + i64::from((hash >> (byte * 8)) as u8))
}

/// Replace `work`'s pairs of `alike` with `with`.
async fn replace_pairs(
    conn: &Connection,
    library: LibraryId,
    work: WorkId,
    alike: Alike,
    with: &[WorkId],
) -> StorageResult<()> {
    let column = alike.column();
    for side in ["work_a", "work_b"] {
        conn.execute(
            &format!("UPDATE photo_duplicate_pairs SET {column} = 0 WHERE {side} = ?1"),
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    for other in with {
        let (low, high) = if work.into_uuid() <= other.into_uuid() {
            (work, *other)
        } else {
            (*other, work)
        };
        conn.execute(
            &format!(
                "INSERT INTO photo_duplicate_pairs (library_id, work_a, work_b, {column}) \
                 VALUES (?1, ?2, ?3, 1) ON CONFLICT(work_a, work_b) DO UPDATE SET {column} = 1"
            ),
            vec![
                id(library.into_uuid()),
                id(low.into_uuid()),
                id(high.into_uuid()),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    for side in ["work_a", "work_b"] {
        conn.execute(
            &format!(
                "DELETE FROM photo_duplicate_pairs WHERE {side} = ?1 \
                 AND same_picture = 0 AND same_moment = 0"
            ),
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    }
    Ok(())
}

/// File `work`'s perceptual hash under its bands and pair it with the
/// photos of `library` whose hashes are close.
pub(crate) async fn pair_by_picture(
    conn: &Connection,
    library: LibraryId,
    work: WorkId,
    hash: u64,
) -> StorageResult<()> {
    conn.execute(
        "DELETE FROM photo_hash_bands WHERE work_id = ?1",
        vec![id(work.into_uuid())],
    )
    .await
    .map_err(map_turso)?;
    let mut seen = HashSet::new();
    let mut alike = Vec::new();
    for band in bands(hash) {
        let mut rows = conn
            .query(
                "SELECT work_id, phash FROM photo_hash_bands WHERE library_id = ?1 AND band = ?2",
                vec![id(library.into_uuid()), Value::Integer(band)],
            )
            .await
            .map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            let other = work_at(&row, 0)?;
            if !seen.insert(other) {
                continue;
            }
            let theirs = col_int(&row.get_value(1).map_err(map_turso)?)? as u64;
            if (hash ^ theirs).count_ones() <= DUPLICATE_HASH_BITS {
                alike.push(other);
            }
        }
        drop(rows);
        conn.execute(
            "INSERT INTO photo_hash_bands (library_id, band, work_id, phash) \
             VALUES (?1, ?2, ?3, ?4)",
            vec![
                id(library.into_uuid()),
                Value::Integer(band),
                id(work.into_uuid()),
                Value::Integer(hash as i64),
            ],
        )
        .await
        .map_err(map_turso)?;
    }
    replace_pairs(conn, library, work, Alike::Picture, &alike).await
}

/// Pair `work` with the photos of its library taken within
/// [`DUPLICATE_MOMENT`] of it whose semantic vectors, under the model its
/// own is from, are close. A photo with no vector has no such pairs.
pub(crate) async fn pair_by_moment(conn: &Connection, work: WorkId) -> StorageResult<()> {
    // Each by its own key: joined, Turso reads every vector under the model.
    let mut rows = conn
        .query(
            "SELECT library_id, taken_at FROM photo_assets WHERE work_id = ?1",
            vec![id(work.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(());
    };
    let library = LibraryId::from_uuid(blob_to_uuid(col_blob(
        &row.get_value(0).map_err(map_turso)?,
    )?)?);
    let taken = text_to_dt(col_text(&row.get_value(1).map_err(map_turso)?)?)?;
    drop(rows);
    let mut rows = conn
        .query(
            "SELECT namespace, vector_blob FROM embeddings \
             WHERE target_kind = ?1 AND target_id = ?2",
            vec![
                Value::Text(PHOTO_EMBEDDING_TARGET.into()),
                id(work.into_uuid()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let Some(row) = rows.next().await.map_err(map_turso)? else {
        return Ok(());
    };
    let namespace = col_text(&row.get_value(0).map_err(map_turso)?)?.to_string();
    let vector =
        super::photo_intelligence::decode(col_blob(&row.get_value(1).map_err(map_turso)?)?);
    drop(rows);
    // The window by the library's time index, then each photo's vector.
    let mut rows = conn
        .query(
            // Left to choose, Turso reads the library through its checksum
            // index and filters it by time.
            "SELECT work_id FROM photo_assets INDEXED BY photo_assets_timeline \
             WHERE library_id = ?1 AND taken_at >= ?2 AND taken_at <= ?3 AND work_id != ?4",
            vec![
                id(library.into_uuid()),
                Value::Text(dt_to_text(taken - DUPLICATE_MOMENT)?),
                Value::Text(dt_to_text(taken + DUPLICATE_MOMENT)?),
                id(work.into_uuid()),
            ],
        )
        .await
        .map_err(map_turso)?;
    let mut window = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        window.push(work_at(&row, 0)?);
    }
    drop(rows);
    let mut alike = Vec::new();
    for other in window {
        let mut rows = conn
            .query(
                "SELECT vector_blob FROM embeddings \
                 WHERE target_kind = ?1 AND target_id = ?2 AND namespace = ?3",
                vec![
                    Value::Text(PHOTO_EMBEDDING_TARGET.into()),
                    id(other.into_uuid()),
                    Value::Text(namespace.clone()),
                ],
            )
            .await
            .map_err(map_turso)?;
        let Some(row) = rows.next().await.map_err(map_turso)? else {
            continue;
        };
        let theirs =
            super::photo_intelligence::decode(col_blob(&row.get_value(0).map_err(map_turso)?)?);
        if theirs.len() == vector.len()
            && theirs.iter().zip(&vector).map(|(a, b)| a * b).sum::<f32>() >= DUPLICATE_COSINE
        {
            alike.push(other);
        }
    }
    replace_pairs(conn, library, work, Alike::Moment, &alike).await
}

pub(crate) async fn pairs(
    conn: &Connection,
    library: LibraryId,
) -> StorageResult<Vec<DuplicatePair>> {
    let mut rows = conn
        .query(
            &format!(
                "SELECT p.work_a, p.work_b, p.same_picture FROM photo_duplicate_pairs p \
                 JOIN photo_assets a ON a.work_id = p.work_a \
                 JOIN photo_assets b ON b.work_id = p.work_b \
                 WHERE p.library_id = ?1 AND {} AND {} AND NOT EXISTS \
                 (SELECT 1 FROM photo_duplicate_dismissals d \
                     WHERE d.work_a = p.work_a AND d.work_b = p.work_b) \
                 ORDER BY a.taken_at, p.work_a, p.work_b",
                listed("a"),
                listed("b"),
            ),
            vec![id(library.into_uuid())],
        )
        .await
        .map_err(map_turso)?;
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        out.push(DuplicatePair {
            a: work_at(&row, 0)?,
            b: work_at(&row, 1)?,
            same_picture: col_int(&row.get_value(2).map_err(map_turso)?)? != 0,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_six_bits_apart_share_a_band() {
        let hash = 0x0123_4567_89AB_CDEFu64;
        // Six bits flipped, each in a byte of its own.
        let other = hash ^ 0x0001_0101_0101_0100;
        let shared = bands(hash)
            .iter()
            .filter(|band| bands(other).contains(band))
            .count();
        assert_eq!(shared, 2);
    }
}
