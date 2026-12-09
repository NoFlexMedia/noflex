// SPDX-License-Identifier: AGPL-3.0-only

//! Semantic search over a Photos library through an int8 index
//! ([`crate::vector_index`]) of each library's vectors under a model: about
//! 790 bytes a photo for SigLIP 2's 768. The database scores the best few
//! hundred exactly and leaves out what isn't listed (trashed, locked, a
//! burst's frames). Photos deleted since the index was built are dropped as
//! a search comes across them.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use noflex_core::{LibraryId, WorkId};
use noflex_storage::{error::StorageResult, photo_intelligence::PHOTO_EMBEDDING_TARGET};
use turso::{Connection, Row, Value};

use crate::{
    convert::{blob_to_uuid, col_blob, uuid_to_blob},
    error::map_turso,
    repo::photo_intelligence::{LISTED, decode, encode},
    vector_index::{Flat, Indexes},
};

/// What every index together may hold, in bytes: 200,000 photos' worth of
/// 768-wide vectors comes to 160 MB.
const BUDGET: usize = 512 << 20;
/// The fewest candidates a search asks the database to score exactly; with
/// int8's error, the true best 20 sit well inside the best 200 it finds.
const MIN_CANDIDATES: usize = 200;
/// Cap the statement size even when a retry needs many more candidates.
const CANDIDATE_BATCH: usize = 200;

type Key = (LibraryId, String);

/// Every library's index. See the module docs.
pub(crate) struct PhotoVectors {
    indexes: Indexes<Key>,
}

impl Default for PhotoVectors {
    fn default() -> Self {
        Self {
            indexes: Indexes::new(BUDGET),
        }
    }
}

impl PhotoVectors {
    /// Take in a vector recorded for `work`, once its transaction has
    /// committed. An index not built yet reads it when it is.
    pub(crate) async fn recorded(
        &self,
        library: LibraryId,
        namespace: &str,
        work: WorkId,
        vector: &[f32],
    ) {
        // Under another model its old vector is gone.
        self.indexes
            .recorded(work, vector, |(lib, ns)| {
                (*lib == library).then(|| ns == namespace)
            })
            .await;
    }

    /// Drop every index, for when the database changes under them.
    pub(crate) fn clear(&self) {
        self.indexes.clear();
    }

    async fn index(
        &self,
        conn: &Connection,
        library: LibraryId,
        namespace: &str,
    ) -> StorageResult<Arc<tokio::sync::Mutex<Flat>>> {
        self.indexes
            .index((library, namespace.to_string()), || {
                read_all(conn, library, namespace)
            })
            .await
    }

    /// `library`'s listed photos nearest `vector` under `namespace`, best
    /// first, with their cosine similarity, as an exact scan would rank
    /// them.
    pub(crate) async fn nearest(
        &self,
        conn: &Connection,
        library: LibraryId,
        namespace: &str,
        vector: &[f32],
        limit: u32,
    ) -> StorageResult<Vec<(WorkId, f32)>> {
        let limit = limit.max(1) as usize;
        let flat = self.index(conn, library, namespace).await?;
        let mut want = (limit * 4).max(MIN_CANDIDATES);
        loop {
            let (candidates, all) = {
                let flat = flat.lock().await;
                (flat.candidates(vector, want), want >= flat.len())
            };
            let scored = score(conn, library, namespace, vector, &candidates).await?;
            if scored.len() >= limit || all {
                let gone = missing(conn, namespace, &candidates, &scored).await?;
                if !gone.is_empty() {
                    let mut flat = flat.lock().await;
                    for work in gone {
                        flat.remove(work);
                    }
                }
                let mut scored = scored;
                scored.truncate(limit);
                return Ok(scored);
            }
            // Most of the best were trashed, locked or burst frames.
            want *= 4;
        }
    }
}

/// Every vector of `library`'s photos under `namespace`.
async fn read_all(conn: &Connection, library: LibraryId, namespace: &str) -> StorageResult<Flat> {
    let mut flat = Flat::default();
    let mut rows = conn
        .query(
            "SELECT e.target_id, e.vector_blob FROM embeddings e \
             JOIN photo_assets a ON a.work_id = e.target_id \
             WHERE e.target_kind = ?1 AND e.namespace = ?2 AND a.library_id = ?3",
            vec![
                Value::Text(PHOTO_EMBEDDING_TARGET.into()),
                Value::Text(namespace.to_string()),
                Value::Blob(uuid_to_blob(library.into_uuid())),
            ],
        )
        .await
        .map_err(map_turso)?;
    while let Some(row) = rows.next().await.map_err(map_turso)? {
        flat.upsert(
            work_at(&row)?,
            &decode(col_blob(&row.get_value(1).map_err(map_turso)?)?),
        );
    }
    Ok(flat)
}

fn work_at(row: &Row) -> StorageResult<WorkId> {
    let id = row.get_value(0).map_err(map_turso)?;
    Ok(WorkId::from_uuid(blob_to_uuid(col_blob(&id)?)?))
}

/// Bind the work IDs and return the rows of a single-column `VALUES` CTE.
fn bind_candidates(works: &[WorkId], params: &mut Vec<Value>) -> String {
    let first = params.len() + 1;
    params.extend(
        works
            .iter()
            .map(|work| Value::Blob(uuid_to_blob(work.into_uuid()))),
    );
    (first..=params.len())
        .map(|i| format!("(?{i})"))
        .collect::<Vec<_>>()
        .join(",")
}

/// The listed ones of `works`, scored exactly against `vector`, best first.
async fn score(
    conn: &Connection,
    library: LibraryId,
    namespace: &str,
    vector: &[f32],
    works: &[WorkId],
) -> StorageResult<Vec<(WorkId, f32)>> {
    let query = encode(vector)?;
    let mut by_work = HashMap::new();
    for chunk in works.chunks(CANDIDATE_BATCH) {
        let mut params = vec![
            Value::Text(namespace.to_string()),
            query.clone(),
            Value::Integer(vector.len() as i64),
            Value::Blob(uuid_to_blob(library.into_uuid())),
        ];
        let ids = bind_candidates(chunk, &mut params);
        // An IN list scans embeddings; drive both index probes from candidates.
        let sql = format!(
            "WITH candidates(work_id) AS (VALUES {ids}) \
             SELECT c.work_id, vector_distance_cos(e.vector_blob, ?2) \
             FROM candidates c \
             CROSS JOIN embeddings e INDEXED BY sqlite_autoindex_embeddings_1 \
                 ON e.target_kind = 'photo' AND e.target_id = c.work_id AND e.namespace = ?1 \
             CROSS JOIN photo_assets a INDEXED BY sqlite_autoindex_photo_assets_1 \
                 ON a.work_id = c.work_id \
             WHERE e.dimensions = ?3 AND a.library_id = ?4 AND {LISTED}"
        );
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            if let Value::Real(distance) = row.get_value(1).map_err(map_turso)? {
                by_work
                    .entry(work_at(&row)?)
                    .or_insert((1.0 - distance) as f32);
            }
        }
    }
    // Keep candidate order on exact ties, including across chunks.
    let mut out: Vec<_> = works
        .iter()
        .filter_map(|work| by_work.remove(work).map(|score| (*work, score)))
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(out)
}

/// Those of `candidates` not in `scored` that have no vector under
/// `namespace` any more: deleted, or analysed again by another model.
async fn missing(
    conn: &Connection,
    namespace: &str,
    candidates: &[WorkId],
    scored: &[(WorkId, f32)],
) -> StorageResult<Vec<WorkId>> {
    let listed: HashSet<WorkId> = scored.iter().map(|(w, _)| *w).collect();
    let unscored: Vec<_> = candidates
        .iter()
        .copied()
        .filter(|work| !listed.contains(work))
        .collect();
    let mut gone = Vec::new();
    for chunk in unscored.chunks(CANDIDATE_BATCH) {
        let mut params = vec![Value::Text(namespace.to_string())];
        let ids = bind_candidates(chunk, &mut params);
        let sql = format!(
            "WITH candidates(work_id) AS (VALUES {ids}) \
             SELECT c.work_id FROM candidates c WHERE NOT EXISTS \
                 (SELECT 1 FROM embeddings e INDEXED BY sqlite_autoindex_embeddings_1 \
                  WHERE e.target_kind = 'photo' AND e.target_id = c.work_id AND e.namespace = ?1)"
        );
        let mut rows = conn.query(&sql, params).await.map_err(map_turso)?;
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            gone.push(work_at(&row)?);
        }
    }
    Ok(gone)
}

#[cfg(test)]
mod tests {
    use noflex_storage::Storage;

    use super::*;
    use crate::TursoStore;

    #[tokio::test]
    async fn retries_across_batches_without_losing_ties_or_live_vectors() {
        let store = TursoStore::open_temp().await.unwrap();
        store.migrate().await.unwrap();
        let conn = store.writers.acquire().await.unwrap();
        let library = LibraryId::new();
        let library_blob = Value::Blob(uuid_to_blob(library.into_uuid()));
        let works: Vec<_> = (0..MIN_CANDIDATES + 3).map(|_| WorkId::new()).collect();
        let tied = &works[MIN_CANDIDATES - 1..=MIN_CANDIDATES];
        let blob = |work: WorkId| Value::Blob(uuid_to_blob(work.into_uuid()));

        conn.execute("BEGIN", ()).await.unwrap();
        conn.execute(
            "INSERT INTO libraries (id, name, kind, paths_json) VALUES (?1, 'p', 'photos', '[]')",
            vec![library_blob.clone()],
        )
        .await
        .unwrap();
        for (i, &work) in works.iter().enumerate() {
            let (locked, vector) = if tied.contains(&work) {
                (false, [0.6, if work == tied[0] { 0.8 } else { -0.8 }])
            } else if i < MIN_CANDIDATES - 1 {
                (i >= 3, [1.0, 0.0])
            } else {
                (true, [0.0, 1.0])
            };
            conn.execute(
                "INSERT INTO works (id, kind, library_id, title, sort_title, added_at, updated_at) \
                 VALUES (?1, 'photo', ?2, 'p', 'p', '2026-01-01', '2026-01-01')",
                vec![blob(work), library_blob.clone()],
            )
            .await
            .unwrap();
            conn.execute(
                "INSERT INTO photo_assets (work_id, library_id, media, taken_at, fidelity, \
                 checksum, taken_month, locked) \
                 VALUES (?1, ?2, 'still', '2026-01-01', 'original', ?1, '2026-01', ?3)",
                vec![
                    blob(work),
                    library_blob.clone(),
                    Value::Integer(i64::from(locked)),
                ],
            )
            .await
            .unwrap();
            conn.execute(
                "INSERT INTO embeddings (target_kind, target_id, namespace, model_id, dimensions, \
                 vector_blob, updated_at) VALUES ('photo', ?1, 'model', 'model', 2, ?2, '2026-01-01')",
                vec![blob(work), encode(&vector).unwrap()],
            )
            .await
            .unwrap();
        }
        conn.execute("COMMIT", ()).await.unwrap();

        let vectors = PhotoVectors::default();
        let flat = vectors.index(&conn, library, "model").await.unwrap();
        let query = [1.0, 0.0];
        // Only one of the exact ties fits in the first round; the retry needs both batches.
        let expected: Vec<_> = flat
            .lock()
            .await
            .candidates(&query, works.len())
            .into_iter()
            .filter(|work| tied.contains(work))
            .collect();
        conn.execute(
            "UPDATE embeddings SET target_kind = 'detection' WHERE target_id = ?1",
            vec![blob(works[0])],
        )
        .await
        .unwrap();
        conn.execute(
            "UPDATE embeddings SET namespace = 'other', model_id = 'other' WHERE target_id = ?1",
            vec![blob(works[1])],
        )
        .await
        .unwrap();
        conn.execute(
            "UPDATE embeddings SET dimensions = 3, vector_blob = ?2 WHERE target_id = ?1",
            vec![blob(works[2]), encode(&[1.0, 0.0, 0.0]).unwrap()],
        )
        .await
        .unwrap();

        let hits = vectors
            .nearest(&conn, library, "model", &query, 2)
            .await
            .unwrap();
        assert_eq!(
            hits.iter().map(|(work, _)| *work).collect::<Vec<_>>(),
            expected
        );
        assert!(hits.iter().all(|(_, score)| (score - 0.6).abs() < 1e-5));
        let flat = flat.lock().await;
        assert_eq!(flat.len(), works.len() - 2);
        let left = flat.candidates(&query, works.len());
        assert!(!left.contains(&works[0]));
        assert!(!left.contains(&works[1]));
    }
}
