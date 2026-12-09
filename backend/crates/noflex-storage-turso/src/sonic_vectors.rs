// SPDX-License-Identifier: AGPL-3.0-only

//! Music's nearest-in-sound reads through an int8 index
//! ([`crate::vector_index`]) per library, kind (`track`, `album` or
//! `artist`) and sound model: about 560 bytes a track for CLAP's 512. The
//! database scores the best few hundred exactly and leaves out what the
//! caller can't see; works whose vector is gone are dropped as a search
//! comes across them.

use std::sync::Arc;

use noflex_core::{LibraryId, UserId, WorkId};
use noflex_storage::error::StorageResult;
use turso::Connection;

use crate::{
    repo::music_sonic,
    vector_index::{Flat, Indexes},
};

/// What every index together may hold, in bytes: 200,000 tracks' worth of
/// 512-wide vectors comes to 110 MB.
const BUDGET: usize = 256 << 20;
/// The fewest candidates a search asks the database to score exactly.
const MIN_CANDIDATES: usize = 200;

type Key = (LibraryId, &'static str, String);

/// Every library's indexes. See the module docs.
pub(crate) struct SonicVectors {
    indexes: Indexes<Key>,
}

impl Default for SonicVectors {
    fn default() -> Self {
        Self {
            indexes: Indexes::new(BUDGET),
        }
    }
}

impl SonicVectors {
    /// Take in `changed` once its transaction has committed: a vector under
    /// its model, or none under any.
    pub(crate) async fn recorded(&self, model: &str, changed: &[music_sonic::Changed]) {
        for (library, kind, work, vector) in changed {
            let holds = |(lib, k, ns): &Key| {
                (lib == library && k == kind).then(|| vector.is_some() && ns == model)
            };
            self.indexes
                .recorded(*work, vector.as_deref().unwrap_or_default(), holds)
                .await;
        }
    }

    /// Drop every index, for when the database changes under them.
    pub(crate) fn clear(&self) {
        self.indexes.clear();
    }

    async fn index(
        &self,
        conn: &Connection,
        (library, kind, namespace): (LibraryId, &'static str, &str),
    ) -> StorageResult<Arc<tokio::sync::Mutex<Flat>>> {
        self.indexes
            .index((library, kind, namespace.to_string()), || {
                music_sonic::read_all(conn, library, kind, namespace)
            })
            .await
    }

    /// `library`'s works of `kind` that `user` can see nearest `vector`
    /// under `namespace`, best first, with their cosine similarity, at least
    /// `limit` of them unless there are fewer, `skip` aside.
    pub(crate) async fn nearest(
        &self,
        conn: &Connection,
        (library, kind, namespace): (LibraryId, &'static str, &str),
        vector: &[f32],
        user: UserId,
        (limit, skip): (u32, Option<WorkId>),
    ) -> StorageResult<Vec<(WorkId, f32)>> {
        let limit = limit.max(1) as usize;
        let flat = self.index(conn, (library, kind, namespace)).await?;
        let mut want = (limit * 4).max(MIN_CANDIDATES);
        loop {
            let (candidates, all) = {
                let flat = flat.lock().await;
                (flat.candidates(vector, want), want >= flat.len())
            };
            let candidates: Vec<WorkId> = candidates
                .into_iter()
                .filter(|work| Some(*work) != skip)
                .collect();
            let scored =
                music_sonic::score(conn, (library, kind, namespace), vector, user, &candidates)
                    .await?;
            if scored.len() >= limit || all {
                let unscored: Vec<WorkId> = candidates
                    .iter()
                    .copied()
                    .filter(|work| !scored.iter().any(|(w, _)| w == work))
                    .collect();
                let gone = music_sonic::without_vector(conn, namespace, &unscored).await?;
                if !gone.is_empty() {
                    let mut flat = flat.lock().await;
                    for work in gone {
                        flat.remove(work);
                    }
                }
                return Ok(scored);
            }
            // Most of the nearest are ones `user` can't see, or skipped.
            want *= 4;
        }
    }
}
