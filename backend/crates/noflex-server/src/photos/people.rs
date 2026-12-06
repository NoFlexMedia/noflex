// SPDX-License-Identifier: AGPL-3.0-only

//! Grouping each library's faces into people and its animals into pets,
//! with `noflex_vision::cluster`'s rules: an owner's corrections stand.

use std::{collections::HashSet, sync::Arc};

use noflex_core::{LibraryId, PhotoClusterId, PhotoDetectionId};
use noflex_plugin_host::{BackgroundStep, BackgroundTaskHandle};
use noflex_storage::{
    Storage,
    photo_intelligence::{ClusterPlan, DetectionKind, DetectionVector},
};
use noflex_vision::cluster::{self, Member, Plan, Settings};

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

/// Runs clustering passes for every library.
pub struct People {
    storage: Arc<dyn Storage>,
    face_model: String,
    pet_model: String,
    /// One pass at a time, so two never plan from the same reads.
    running: tokio::sync::Mutex<()>,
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
        }
    }

    fn of(&self, kind: DetectionKind) -> (&str, Settings) {
        match kind {
            DetectionKind::Face => (&self.face_model, FACES),
            DetectionKind::Pet => (&self.pet_model, PETS),
        }
    }

    async fn members(
        &self,
        library: LibraryId,
        kind: DetectionKind,
    ) -> Option<Vec<Member<PhotoDetectionId, PhotoClusterId>>> {
        let (namespace, _) = self.of(kind);
        match self
            .storage
            .photo_detection_vectors(library, kind, namespace)
            .await
        {
            Ok(vectors) => Some(vectors.into_iter().map(member).collect()),
            Err(error) => {
                tracing::warn!(%error, "photos: reading faces to group failed");
                None
            }
        }
    }

    async fn apply(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        plan: Plan<PhotoDetectionId, PhotoClusterId>,
    ) {
        if plan.is_empty() {
            return;
        }
        let plan = ClusterPlan {
            create: plan
                .create
                .into_iter()
                .map(|members| (PhotoClusterId::new(), members))
                .collect(),
            assign: plan.assign,
        };
        if let Err(error) = self
            .storage
            .apply_photo_cluster_plan(library, kind, &plan)
            .await
        {
            tracing::warn!(%error, "photos: grouping faces failed");
        }
    }

    /// Put `library`'s new faces and pets with whoever they look like.
    pub async fn assign_new(&self, library: LibraryId) {
        let _running = self.running.lock().await;
        for kind in [DetectionKind::Face, DetectionKind::Pet] {
            let Some(members) = self.members(library, kind).await else {
                continue;
            };
            let (_, settings) = self.of(kind);
            self.apply(library, kind, cluster::assign_new(&members, &settings))
                .await;
        }
    }

    /// Regroup `library`'s faces or pets that its owner hasn't confirmed.
    pub async fn recluster(&self, library: LibraryId, kind: DetectionKind) {
        let _running = self.running.lock().await;
        let Some(members) = self.members(library, kind).await else {
            return;
        };
        let confirmed: HashSet<PhotoClusterId> =
            match self.storage.photo_clusters(library, kind, true).await {
                Ok(clusters) => clusters
                    .into_iter()
                    .filter(|cluster| cluster.confirmed)
                    .map(|cluster| cluster.id)
                    .collect(),
                Err(error) => {
                    tracing::warn!(%error, "photos: reading people failed");
                    return;
                }
            };
        let (_, settings) = self.of(kind);
        // DBSCAN compares every pair: a quarter of a minute for ten thousand
        // faces, four times that for twice as many.
        let plan = tokio::task::spawn_blocking(move || {
            cluster::recluster(&members, &confirmed, &settings)
        })
        .await;
        match plan {
            Ok(plan) => self.apply(library, kind, plan).await,
            Err(error) => tracing::warn!(%error, "photos: grouping faces panicked"),
        }
    }

    /// Regroup every library with faces or pets in nobody.
    pub async fn recluster_all(&self, task: &BackgroundTaskHandle) {
        let run = task.start();
        run.step(BackgroundStep::GroupingFaces, None);
        for kind in [DetectionKind::Face, DetectionKind::Pet] {
            let libraries = match self.storage.photo_libraries_unclustered(kind).await {
                Ok(libraries) => libraries,
                Err(error) => {
                    tracing::warn!(%error, "photos: listing libraries to group failed");
                    continue;
                }
            };
            for library in libraries {
                self.recluster(library, kind).await;
                run.finished(true);
            }
        }
    }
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
