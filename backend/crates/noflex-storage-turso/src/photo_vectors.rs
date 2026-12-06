// SPDX-License-Identifier: AGPL-3.0-only

//! Semantic search over a Photos library without scanning its vectors in
//! SQL: Turso has no dense vector index, and scoring every row took 0.4 s
//! at 50,000 photos and 2 s at 200,000.
//!
//! Each library's vectors under a model are kept in memory as int8, a byte
//! a dimension and a scale a vector (about 790 bytes a photo for SigLIP 2's
//! 768), built the first time the library is searched and kept up to date
//! as vectors are recorded. A search scores every one of them, takes the
//! best few hundred, and asks the database for those alone, which scores
//! them exactly and leaves out what isn't listed (trashed, locked, a
//! burst's frames). Photos deleted since the index was built are dropped as
//! a search comes across them.
//!
//! Indexes not searched for [`IDLE`] are dropped, and the least recently
//! searched go first once all of them pass [`BUDGET`].

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use noflex_core::{LibraryId, WorkId};
use noflex_storage::{
    error::{StorageError, StorageResult},
    photo_intelligence::PHOTO_EMBEDDING_TARGET,
};
use turso::{Connection, Value};

use crate::{
    convert::{blob_to_uuid, col_blob, uuid_to_blob},
    error::map_turso,
    repo::photo_intelligence::decode,
};

/// How long an index is kept without a search.
const IDLE: Duration = Duration::from_secs(30 * 60);
/// What every index together may hold, in bytes: 200,000 photos' worth of
/// 768-wide vectors comes to 160 MB.
const BUDGET: usize = 512 << 20;
/// The fewest candidates a search asks the database to score exactly; with
/// int8's error, the true best 20 sit well inside the best 200 it finds.
const MIN_CANDIDATES: usize = 200;

/// One library's vectors under one model.
#[derive(Default)]
struct Flat {
    dimensions: usize,
    ids: Vec<WorkId>,
    /// `ids.len() * dimensions` codes, one vector after another.
    codes: Vec<i8>,
    /// What a code of 127 stands for, per vector.
    scales: Vec<f32>,
    slot: HashMap<WorkId, usize>,
}

/// A vector as int8 codes and their scale, unit length first.
fn quantize(vector: &[f32]) -> (Vec<i8>, f32) {
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    let peak =
        vector.iter().fold(0.0f32, |peak, v| peak.max(v.abs())) / norm.max(f32::MIN_POSITIVE);
    if peak == 0.0 || !peak.is_finite() {
        return (vec![0; vector.len()], 0.0);
    }
    let factor = 127.0 / (peak * norm);
    (
        vector
            .iter()
            .map(|v| (v * factor).round().clamp(-127.0, 127.0) as i8)
            .collect(),
        peak / 127.0,
    )
}

fn dot_i8(a: &[i8], b: &[i8]) -> i32 {
    // Sixteen lanes summed apart, which the compiler turns into SIMD
    // multiply-adds.
    let mut lanes = [0i32; 16];
    let (a_chunks, a_rest) = a.as_chunks::<16>();
    let (b_chunks, b_rest) = b.as_chunks::<16>();
    for (x, y) in a_chunks.iter().zip(b_chunks) {
        for lane in 0..16 {
            lanes[lane] += i32::from(x[lane]) * i32::from(y[lane]);
        }
    }
    let tail: i32 = a_rest
        .iter()
        .zip(b_rest)
        .map(|(x, y)| i32::from(*x) * i32::from(*y))
        .sum();
    lanes.iter().sum::<i32>() + tail
}

impl Flat {
    fn bytes(&self) -> usize {
        self.codes.len() + self.ids.len() * (16 + 4 + 24)
    }

    fn upsert(&mut self, work: WorkId, vector: &[f32]) {
        if self.ids.is_empty() && self.dimensions == 0 {
            self.dimensions = vector.len();
        }
        if vector.len() != self.dimensions {
            return;
        }
        let (codes, scale) = quantize(vector);
        match self.slot.get(&work) {
            Some(&at) => {
                self.codes[at * self.dimensions..(at + 1) * self.dimensions]
                    .copy_from_slice(&codes);
                self.scales[at] = scale;
            }
            None => {
                self.slot.insert(work, self.ids.len());
                self.ids.push(work);
                self.codes.extend_from_slice(&codes);
                self.scales.push(scale);
            }
        }
    }

    fn remove(&mut self, work: WorkId) {
        let Some(at) = self.slot.remove(&work) else {
            return;
        };
        let last = self.ids.len() - 1;
        if at != last {
            let moved = self.ids[last];
            self.ids.swap(at, last);
            self.scales.swap(at, last);
            let d = self.dimensions;
            let (head, tail) = self.codes.split_at_mut(last * d);
            head[at * d..(at + 1) * d].copy_from_slice(&tail[..d]);
            self.slot.insert(moved, at);
        }
        self.ids.pop();
        self.scales.pop();
        self.codes.truncate(last * self.dimensions);
    }

    /// The `count` vectors nearest `query` by their codes, best first.
    fn candidates(&self, query: &[f32], count: usize) -> Vec<WorkId> {
        if query.len() != self.dimensions || self.ids.is_empty() {
            return Vec::new();
        }
        let (query, _) = quantize(query);
        let mut scored: Vec<(f32, u32)> = self
            .codes
            .chunks_exact(self.dimensions)
            .zip(&self.scales)
            .enumerate()
            .map(|(at, (codes, scale))| (dot_i8(&query, codes) as f32 * scale, at as u32))
            .collect();
        let count = count.min(scored.len());
        if count < scored.len() {
            scored.select_nth_unstable_by(count, |a, b| b.0.total_cmp(&a.0));
            scored.truncate(count);
        }
        scored.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        scored
            .into_iter()
            .map(|(_, at)| self.ids[at as usize])
            .collect()
    }
}

type Key = (LibraryId, String);

/// An index being built, or built, and when it was last searched.
struct Entry {
    flat: Arc<tokio::sync::Mutex<Flat>>,
    used: Instant,
    bytes: usize,
}

/// Every library's index. See the module docs.
#[derive(Default)]
pub(crate) struct PhotoVectors {
    entries: Mutex<HashMap<Key, Entry>>,
}

impl PhotoVectors {
    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<Key, Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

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
        let flats: Vec<(bool, Arc<tokio::sync::Mutex<Flat>>)> = self
            .entries()
            .iter()
            .filter(|((lib, _), _)| *lib == library)
            .map(|((_, ns), entry)| (ns == namespace, entry.flat.clone()))
            .collect();
        for (same, flat) in flats {
            let mut flat = flat.lock().await;
            if same {
                flat.upsert(work, vector);
            } else {
                flat.remove(work);
            }
        }
    }

    /// Drop every index, for when the database changes under them.
    pub(crate) fn clear(&self) {
        self.entries().clear();
    }

    /// The index of `library` under `namespace`, built if it isn't. The
    /// entry is in place, its lock held, before the build reads anything, so
    /// a vector recorded meanwhile waits and lands after.
    async fn index(
        &self,
        conn: &Connection,
        library: LibraryId,
        namespace: &str,
    ) -> StorageResult<Arc<tokio::sync::Mutex<Flat>>> {
        let now = Instant::now();
        let (flat, mut building) = {
            let mut entries = self.entries();
            entries.retain(|_, entry| now.duration_since(entry.used) < IDLE);
            let key = (library, namespace.to_string());
            if let Some(entry) = entries.get_mut(&key) {
                entry.used = now;
                return Ok(entry.flat.clone());
            }
            let flat = Arc::new(tokio::sync::Mutex::new(Flat::default()));
            let building = flat
                .clone()
                .try_lock_owned()
                .map_err(|_| StorageError::Backend("a fresh index was locked".into()))?;
            entries.insert(
                key,
                Entry {
                    flat: flat.clone(),
                    used: now,
                    bytes: 0,
                },
            );
            (flat, building)
        };
        let built = read_all(conn, library, namespace, &mut building).await;
        let bytes = building.bytes();
        drop(building);
        let mut entries = self.entries();
        let key = (library, namespace.to_string());
        if built.is_err() {
            entries.remove(&key);
            built?;
        }
        if let Some(entry) = entries.get_mut(&key) {
            entry.bytes = bytes;
        }
        let mut total: usize = entries.values().map(|entry| entry.bytes).sum();
        while total > BUDGET && entries.len() > 1 {
            let Some(oldest) = entries
                .iter()
                .filter(|(k, _)| **k != key)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            total -= entries.remove(&oldest).map_or(0, |entry| entry.bytes);
        }
        Ok(flat)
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
                (flat.candidates(vector, want), want >= flat.ids.len())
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

/// Read every vector of `library`'s photos under `namespace` into `flat`.
async fn read_all(
    conn: &Connection,
    library: LibraryId,
    namespace: &str,
    flat: &mut Flat,
) -> StorageResult<()> {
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
        let work = WorkId::from_uuid(blob_to_uuid(col_blob(
            &row.get_value(0).map_err(map_turso)?,
        )?)?);
        flat.upsert(
            work,
            &decode(col_blob(&row.get_value(1).map_err(map_turso)?)?),
        );
    }
    Ok(())
}

/// The listed ones of `works`, scored exactly against `vector`, best first.
/// Each is looked up alone: Turso reads `embeddings` whole for an `IN` list.
async fn score(
    conn: &Connection,
    library: LibraryId,
    namespace: &str,
    vector: &[f32],
    works: &[WorkId],
) -> StorageResult<Vec<(WorkId, f32)>> {
    let query = crate::repo::photo_intelligence::encode(vector)?;
    let sql = format!(
        "SELECT vector_distance_cos(e.vector_blob, ?2) \
         FROM embeddings e JOIN photo_assets a ON a.work_id = e.target_id \
         WHERE e.target_kind = 'photo' AND e.target_id = ?5 AND e.namespace = ?1 \
         AND e.dimensions = ?3 AND a.library_id = ?4 AND {}",
        crate::repo::photo_intelligence::LISTED
    );
    let mut out = Vec::with_capacity(works.len());
    for work in works {
        let mut rows = conn
            .query(
                &sql,
                vec![
                    Value::Text(namespace.to_string()),
                    query.clone(),
                    Value::Integer(vector.len() as i64),
                    Value::Blob(uuid_to_blob(library.into_uuid())),
                    Value::Blob(uuid_to_blob(work.into_uuid())),
                ],
            )
            .await
            .map_err(map_turso)?;
        if let Some(row) = rows.next().await.map_err(map_turso)?
            && let Value::Real(distance) = row.get_value(0).map_err(map_turso)?
        {
            out.push((*work, (1.0 - distance) as f32));
        }
    }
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
    let listed: std::collections::HashSet<WorkId> = scored.iter().map(|(w, _)| *w).collect();
    let mut gone = Vec::new();
    for work in candidates.iter().filter(|w| !listed.contains(w)) {
        let mut rows = conn
            .query(
                "SELECT 1 FROM embeddings WHERE target_kind = 'photo' \
                 AND target_id = ?2 AND namespace = ?1",
                vec![
                    Value::Text(namespace.to_string()),
                    Value::Blob(uuid_to_blob(work.into_uuid())),
                ],
            )
            .await
            .map_err(map_turso)?;
        if rows.next().await.map_err(map_turso)?.is_none() {
            gone.push(*work);
        }
    }
    Ok(gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn int8_codes_keep_cosines_close() {
        let a: Vec<f32> = (0..768)
            .map(|i| ((i * 37 % 101) as f32 - 50.0) / 50.0)
            .collect();
        let b: Vec<f32> = (0..768)
            .map(|i| ((i * 53 % 89) as f32 - 44.0) / 44.0)
            .collect();
        let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let exact = a.iter().zip(&b).map(|(x, y)| x * y).sum::<f32>() / (norm(&a) * norm(&b));
        let (qa, sa) = quantize(&a);
        let (qb, sb) = quantize(&b);
        let approx = dot_i8(&qa, &qb) as f32 * sa * sb;
        assert!((exact - approx).abs() < 0.01, "{exact} vs {approx}");
    }

    #[test]
    fn a_removed_vector_leaves_the_rest_in_place() {
        let mut flat = Flat::default();
        let works: Vec<WorkId> = (0..3).map(|_| WorkId::new()).collect();
        for (n, work) in works.iter().enumerate() {
            let mut v = vec![0.0; 4];
            v[n] = 1.0;
            flat.upsert(*work, &v);
        }
        flat.remove(works[0]);
        assert_eq!(flat.candidates(&[0.0, 0.0, 1.0, 0.0], 1), vec![works[2]]);
        assert_eq!(flat.candidates(&[0.0, 1.0, 0.0, 0.0], 1), vec![works[1]]);
        assert_eq!(flat.ids.len(), 2);
    }
}
