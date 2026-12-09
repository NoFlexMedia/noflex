// SPDX-License-Identifier: AGPL-3.0-only

//! Nearest-vector search without scanning vectors in SQL: Turso has no dense
//! vector index, and scoring every row took 0.4 s at 50,000 photos and 2 s
//! at 200,000.
//!
//! A set of vectors (a library's photos under one model, say) is kept in
//! memory as int8, a byte a dimension and a scale a vector, built the first
//! time it's searched and kept up to date as vectors are recorded. A search
//! scores every one of them by its codes and takes the best few hundred,
//! which its caller has the database score exactly, leaving out what the
//! caller may not see.
//!
//! Sets not searched for [`IDLE`] are dropped, and the least recently
//! searched go first once all of them pass their [`Indexes`]' budget.

use std::{
    collections::HashMap,
    future::Future,
    hash::Hash,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use noflex_core::WorkId;
use noflex_storage::error::{StorageError, StorageResult};

/// How long a set is kept without a search.
const IDLE: Duration = Duration::from_secs(30 * 60);

/// One set's vectors.
#[derive(Default)]
pub(crate) struct Flat {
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

    /// How many vectors it holds.
    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }

    /// Hold `vector` for `work`, in place of any it had. A vector of another
    /// width than the first one's is ignored.
    pub(crate) fn upsert(&mut self, work: WorkId, vector: &[f32]) {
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

    pub(crate) fn remove(&mut self, work: WorkId) {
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
    pub(crate) fn candidates(&self, query: &[f32], count: usize) -> Vec<WorkId> {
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

/// A set being built, or built, and when it was last searched.
struct Entry {
    flat: Arc<tokio::sync::Mutex<Flat>>,
    used: Instant,
    bytes: usize,
}

/// Every set of one kind, by key. See the module docs.
pub(crate) struct Indexes<K> {
    entries: Mutex<HashMap<K, Entry>>,
    /// What every set together may hold, in bytes.
    budget: usize,
}

impl<K: Clone + Eq + Hash> Indexes<K> {
    /// Sets that may hold `budget` bytes together.
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            entries: Mutex::default(),
            budget,
        }
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<K, Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Take in a vector recorded for `work`, once its transaction has
    /// committed: each set `holds` says `Some(true)` of takes it, each it
    /// says `Some(false)` of drops `work`'s, and the rest are left be. A set
    /// not built yet reads it when it is.
    pub(crate) async fn recorded(
        &self,
        work: WorkId,
        vector: &[f32],
        holds: impl Fn(&K) -> Option<bool>,
    ) {
        let flats: Vec<(bool, Arc<tokio::sync::Mutex<Flat>>)> = self
            .entries()
            .iter()
            .filter_map(|(key, entry)| holds(key).map(|takes| (takes, entry.flat.clone())))
            .collect();
        for (takes, flat) in flats {
            let mut flat = flat.lock().await;
            if takes {
                flat.upsert(work, vector);
            } else {
                flat.remove(work);
            }
        }
    }

    /// Drop every set, for when the database changes under them.
    pub(crate) fn clear(&self) {
        self.entries().clear();
    }

    /// The set under `key`, built by `build` if it isn't. The entry is in
    /// place, its lock held, before the build reads anything, so a vector
    /// recorded meanwhile waits and lands after.
    pub(crate) async fn index<F>(
        &self,
        key: K,
        build: impl FnOnce() -> F,
    ) -> StorageResult<Arc<tokio::sync::Mutex<Flat>>>
    where
        F: Future<Output = StorageResult<Flat>>,
    {
        let now = Instant::now();
        let (flat, mut building) = {
            let mut entries = self.entries();
            entries.retain(|_, entry| now.duration_since(entry.used) < IDLE);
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
                key.clone(),
                Entry {
                    flat: flat.clone(),
                    used: now,
                    bytes: 0,
                },
            );
            (flat, building)
        };
        let built = build().await;
        let mut entries = self.entries();
        let built = match built {
            Ok(built) => built,
            Err(error) => {
                entries.remove(&key);
                return Err(error);
            }
        };
        *building = built;
        let bytes = building.bytes();
        drop(building);
        if let Some(entry) = entries.get_mut(&key) {
            entry.bytes = bytes;
        }
        let mut total: usize = entries.values().map(|entry| entry.bytes).sum();
        while total > self.budget && entries.len() > 1 {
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
        assert_eq!(flat.len(), 2);
    }

    #[test]
    fn candidates_rank_by_cosine_whatever_the_length() {
        let mut flat = Flat::default();
        let near = WorkId::new();
        let middle = WorkId::new();
        let far = WorkId::new();
        // Lengths differ; only the angle to the query counts.
        flat.upsert(far, &[-3.0, 0.5, 0.0]);
        flat.upsert(near, &[0.2, 0.01, 0.0]);
        flat.upsert(middle, &[5.0, 4.0, 1.0]);
        assert_eq!(
            flat.candidates(&[1.0, 0.0, 0.0], 3),
            vec![near, middle, far]
        );
        assert_eq!(flat.candidates(&[1.0, 0.0, 0.0], 2), vec![near, middle]);
    }

    #[tokio::test]
    async fn a_recorded_vector_lands_only_where_its_key_takes_it() {
        let indexes: Indexes<&str> = Indexes::new(1 << 20);
        let work = WorkId::new();
        let before = WorkId::new();
        let built = |vector: [f32; 2]| async move {
            let mut flat = Flat::default();
            flat.upsert(before, &vector);
            Ok(flat)
        };
        let a = indexes.index("a", || built([1.0, 0.0])).await.unwrap();
        let b = indexes.index("b", || built([0.0, 1.0])).await.unwrap();
        indexes
            .recorded(work, &[1.0, 1.0], |key| (*key == "a").then_some(true))
            .await;
        assert_eq!(a.lock().await.len(), 2);
        assert_eq!(b.lock().await.len(), 1);
        indexes
            .recorded(work, &[1.0, 1.0], |key| Some(*key == "b"))
            .await;
        assert_eq!(a.lock().await.len(), 1);
        assert_eq!(b.lock().await.len(), 2);
        // Built once: a second ask doesn't read again.
        let again = indexes
            .index("a", || async { Err(StorageError::Backend("read".into())) })
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&a, &again));
    }
}
