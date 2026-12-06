// SPDX-License-Identifier: AGPL-3.0-only

//! Grouping each library's faces into people and its animals into pets,
//! with `noflex_vision::cluster`'s rules: an owner's corrections stand.
//!
//! Two passes, both run by the worker in `cluster_worker.rs`:
//!
//! - [`People::incremental`] places detections no pass has considered: they
//!   join the nearest cluster's centroid (kept in the store as a sum, so no
//!   other member is read) or found groups with each other and the strays
//!   near them, and are marked considered either way.
//! - [`People::full`] regroups everything not confirmed from scratch, once
//!   a day or once strays have gathered.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use noflex_core::{LibraryId, PhotoClusterId, PhotoDetectionId};
use noflex_storage::{
    Storage, StorageError,
    photo_intelligence::{
        ClusterCentroid, ClusterPlan, DetectionKind, DetectionPool, DetectionVector, FullPass,
    },
};
use noflex_vision::{
    cluster::{self, Member, Plan, Settings},
    dot, normalize,
};
use time::OffsetDateTime;

/// KP-RPE's: DBSCAN at 0.45 keeps 97.7% or more of the pairs it groups
/// right on LFW, CALFW and CPLFW, 0.15 above where it starts chaining
/// strangers (`noflex-vision/AGENTS.md`). A side profile sits low, so it
/// joins someone but rarely founds a person with only its kind.
const FACES: Settings = Settings {
    join: 0.40,
    neighbour: 0.45,
    min_points: 2,
    min_quality: 0.3,
};

/// The pet model's: 0.23–0.61 within one animal, under 0.22 between two of
/// a species.
const PETS: Settings = Settings {
    join: 0.35,
    neighbour: 0.40,
    min_points: 2,
    min_quality: 0.2,
};

/// Detections read from the store at a time: about 8 MB of face vectors.
const PAGE: u32 = 4096;
/// New detections placed in one pass. Each that no cluster takes is scored
/// against every stray, so a backlog is placed a batch at a time.
const BATCH: u32 = 1024;

/// Runs clustering passes for every library.
pub struct People {
    pub(super) storage: Arc<dyn Storage>,
    face_model: String,
    pet_model: String,
    /// One pass at a time, so two never plan from the same reads.
    running: tokio::sync::Mutex<()>,
    /// Set when analysis has found faces or pets to place.
    pub(super) wake: tokio::sync::Notify,
}

impl People {
    /// `face_model` and `pet_model` are the namespaces their vectors are
    /// stored under.
    pub fn new(storage: Arc<dyn Storage>, face_model: String, pet_model: String) -> Self {
        Self {
            storage,
            face_model,
            pet_model,
            running: tokio::sync::Mutex::new(()),
            wake: tokio::sync::Notify::new(),
        }
    }

    /// Ask for the new faces and pets to be placed soon.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    fn of(&self, kind: DetectionKind) -> (&str, Settings) {
        match kind {
            DetectionKind::Face => (&self.face_model, FACES),
            DetectionKind::Pet => (&self.pet_model, PETS),
        }
    }

    /// Place a batch of `library`'s detections of `kind` that no pass has
    /// considered, returning whether there may be more. See the module docs.
    pub async fn incremental(
        &self,
        library: LibraryId,
        kind: DetectionKind,
    ) -> Result<bool, StorageError> {
        let _running = self.running.lock().await;
        let (namespace, settings) = self.of(kind);
        let new: Vec<_> = self
            .storage
            .photo_detection_vector_page(library, kind, namespace, DetectionPool::New, None, BATCH)
            .await?
            .into_iter()
            .map(member)
            .collect();
        if new.is_empty() {
            return Ok(false);
        }
        let more = new.len() == BATCH as usize;
        let sums: HashMap<PhotoClusterId, ClusterCentroid> = self
            .storage
            .refresh_photo_cluster_centroids(library, kind, namespace)
            .await?
            .into_iter()
            .map(|centroid| (centroid.cluster, centroid))
            .collect();
        let centroids: HashMap<PhotoClusterId, Vec<f32>> = sums
            .iter()
            .map(|(cluster, centroid)| (*cluster, normalize(centroid.sum.clone())))
            .collect();
        // Those no cluster takes look for strays near them.
        let joined: HashSet<PhotoDetectionId> =
            cluster::incremental(&new, &[], &centroids, &settings)
                .assign
                .into_iter()
                .map(|(detection, _)| detection)
                .collect();
        let probes: Arc<Vec<Vec<f32>>> = Arc::new(
            new.iter()
                .filter(|m| !joined.contains(&m.id) && m.quality >= settings.min_quality)
                .map(|m| m.vector.clone())
                .collect(),
        );
        let mut noise = Vec::new();
        let mut after = None;
        while !probes.is_empty() {
            let page = self
                .storage
                .photo_detection_vector_page(
                    library,
                    kind,
                    namespace,
                    DetectionPool::Unplaced,
                    after,
                    PAGE,
                )
                .await?;
            let Some(last) = page.last() else {
                break;
            };
            after = Some(last.id);
            let full = page.len() == PAGE as usize;
            let probes = probes.clone();
            noise.extend(
                tokio::task::spawn_blocking(move || {
                    page.into_iter()
                        .filter(|stray| {
                            probes
                                .iter()
                                .any(|probe| dot(probe, &stray.vector) >= settings.neighbour)
                        })
                        .map(member)
                        .collect::<Vec<_>>()
                })
                .await
                .map_err(|error| StorageError::Backend(Box::new(error)))?,
            );
            if !full {
                break;
            }
        }
        let plan = cluster::incremental(&new, &noise, &centroids, &settings);
        let considered = new.iter().map(|m| m.id).collect();
        let vectors: HashMap<PhotoDetectionId, &[f32]> = new
            .iter()
            .chain(&noise)
            .map(|m| (m.id, m.vector.as_slice()))
            .collect();
        let mut plan = stored(plan);
        plan.considered = considered;
        plan.centroids = centroids_after(&plan, &sums, &vectors);
        self.storage
            .apply_photo_cluster_plan(library, kind, &plan)
            .await?;
        Ok(more)
    }

    /// Regroup `library`'s faces or pets that its owner hasn't confirmed,
    /// on up to `threads` threads.
    pub async fn full(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        threads: usize,
    ) -> Result<(), StorageError> {
        let _running = self.running.lock().await;
        let (namespace, settings) = self.of(kind);
        let at = OffsetDateTime::now_utc();
        let members: Vec<_> = self
            .storage
            .photo_detection_vectors(library, kind, namespace)
            .await?
            .into_iter()
            .map(member)
            .collect();
        let confirmed: HashSet<PhotoClusterId> = self
            .storage
            .photo_clusters(library, kind, true)
            .await?
            .into_iter()
            .filter(|cluster| cluster.confirmed)
            .map(|cluster| cluster.id)
            .collect();
        let Some(through) = members.iter().map(|m| m.id).max_by_key(|id| id.into_uuid()) else {
            return Ok(());
        };
        let plan = tokio::task::spawn_blocking(move || {
            cluster::recluster(&members, &confirmed, &settings, threads)
        })
        .await
        .map_err(|error| StorageError::Backend(Box::new(error)))?;
        let mut plan = stored(plan);
        plan.full = Some(FullPass { through, at });
        self.storage
            .apply_photo_cluster_plan(library, kind, &plan)
            .await
    }
}

/// `plan` as the store takes it, each new cluster with an id.
fn stored(plan: Plan<PhotoDetectionId, PhotoClusterId>) -> ClusterPlan {
    ClusterPlan {
        create: plan
            .create
            .into_iter()
            .map(|members| (PhotoClusterId::new(), members))
            .collect(),
        assign: plan.assign,
        ..ClusterPlan::default()
    }
}

/// The centroids of the clusters `plan` adds to or makes, with what it adds
/// summed in.
fn centroids_after(
    plan: &ClusterPlan,
    sums: &HashMap<PhotoClusterId, ClusterCentroid>,
    vectors: &HashMap<PhotoDetectionId, &[f32]>,
) -> Vec<ClusterCentroid> {
    let mut after: HashMap<PhotoClusterId, ClusterCentroid> = HashMap::new();
    let added = plan
        .assign
        .iter()
        .map(|(detection, cluster)| (*cluster, *detection))
        .chain(
            plan.create
                .iter()
                .flat_map(|(cluster, members)| members.iter().map(|m| (*cluster, *m))),
        );
    for (cluster, detection) in added {
        let Some(vector) = vectors.get(&detection) else {
            continue;
        };
        let centroid = after.entry(cluster).or_insert_with(|| {
            sums.get(&cluster).cloned().unwrap_or(ClusterCentroid {
                cluster,
                sum: vec![0.0; vector.len()],
                members: 0,
            })
        });
        if centroid.sum.len() == vector.len() {
            centroid
                .sum
                .iter_mut()
                .zip(*vector)
                .for_each(|(total, value)| *total += value);
            centroid.members += 1;
        }
    }
    after.into_values().collect()
}

fn member(vector: DetectionVector) -> Member<PhotoDetectionId, PhotoClusterId> {
    Member {
        id: vector.id,
        vector: vector.vector,
        quality: vector.quality,
        cluster: vector.cluster_id,
        by_user: vector.by_user,
        rejected: vector.rejected,
    }
}
