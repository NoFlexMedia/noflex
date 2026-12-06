// SPDX-License-Identifier: AGPL-3.0-only

//! [`PhotoIntelligenceStorage`] for Turso; the SQL is in
//! `repo/photo_intelligence.rs`.

use async_trait::async_trait;
use noflex_core::{LibraryId, PhotoClusterId, PhotoDetectionId, TagId, WorkId};
use noflex_storage::{
    PhotoIntelligenceStorage, StorageError, StorageResult,
    photo_intelligence::{
        AnalysisRecord, AnalysisSlot, ClusterCentroid, ClusterPlan, ClusteringState, DetectionKind,
        DetectionPool, DetectionVector, DuplicatePair, PendingAnalysis, PhotoCluster,
        PhotoDetection, PhotoMapPoint, PhotoPlace, PhotoSearchLists, PhotoSearchQuery,
        SlotProgress,
    },
    photos::PhotoAsset,
};

// `transact!` names `transaction` and `StorageError` as its caller sees them.
use crate::{
    TursoStore,
    repo::photo_intelligence as repo,
    transaction::{self, Lane},
};

#[async_trait]
impl PhotoIntelligenceStorage for TursoStore {
    async fn photo_analysis_pending(
        &self,
        slots: &[AnalysisSlot],
        limit: u32,
        after: Option<WorkId>,
    ) -> StorageResult<Vec<PendingAnalysis>> {
        let (_schema, conn) = self.reader().await?;
        repo::pending(&conn, slots, limit, after).await
    }

    async fn photo_analysis_progress(
        &self,
        library: LibraryId,
        slots: &[AnalysisSlot],
    ) -> StorageResult<Vec<SlotProgress>> {
        let (_schema, conn) = self.reader().await?;
        repo::progress(&conn, library, slots).await
    }

    async fn record_photo_analysis(&self, record: &AnalysisRecord) -> StorageResult<()> {
        // Serial: it replaces detections other writes may be pointing at.
        let library = transact!(self, Lane::Serial, |conn| repo::record(conn, record))?;
        if let Some((slot, vector)) = &record.semantic {
            self.photo_vectors
                .recorded(library, &slot.model, record.work_id, vector)
                .await;
        }
        Ok(())
    }

    async fn prune_photo_vectors(&self) -> StorageResult<u64> {
        transact!(self, Lane::Serial, |conn| repo::prune_vectors(conn))
    }

    async fn photo_nearest(
        &self,
        library: LibraryId,
        namespace: &str,
        vector: &[f32],
        limit: u32,
    ) -> StorageResult<Vec<(WorkId, f32)>> {
        let (_schema, conn) = self.reader().await?;
        self.photo_vectors
            .nearest(&conn, library, namespace, vector, limit)
            .await
    }

    async fn photo_search_lists(
        &self,
        library: LibraryId,
        query: &PhotoSearchQuery,
    ) -> StorageResult<PhotoSearchLists> {
        let (_schema, conn) = self.reader().await?;
        let mut lists = repo::search_lists(&conn, library, query).await?;
        if let Some((namespace, vector)) = &query.vector {
            lists.semantic = self
                .photo_vectors
                .nearest(&conn, library, namespace, vector, query.limit)
                .await?;
        }
        Ok(lists)
    }

    async fn photo_assets_in(
        &self,
        library: LibraryId,
        ids: &[WorkId],
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::assets_in(&conn, library, ids).await
    }

    async fn photo_detection_vectors(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
    ) -> StorageResult<Vec<DetectionVector>> {
        let (_schema, conn) = self.reader().await?;
        repo::detection_vectors(&conn, library, kind, namespace).await
    }

    async fn photo_libraries_unclustered(
        &self,
        kind: DetectionKind,
    ) -> StorageResult<Vec<LibraryId>> {
        let (_schema, conn) = self.reader().await?;
        repo::libraries_unclustered(&conn, kind).await
    }

    async fn photo_detection_vector_page(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
        pool: DetectionPool,
        after: Option<PhotoDetectionId>,
        limit: u32,
    ) -> StorageResult<Vec<DetectionVector>> {
        let (_schema, conn) = self.reader().await?;
        crate::repo::photo_clustering::page(&conn, library, kind, namespace, pool, after, limit)
            .await
    }

    async fn refresh_photo_cluster_centroids(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
    ) -> StorageResult<Vec<ClusterCentroid>> {
        // Every change to a cluster's members writes its row, so one made
        // while this reads them conflicts with its write and it runs again.
        transact!(self, Lane::Concurrent, |conn| {
            crate::repo::photo_clustering::refresh_centroids(conn, library, kind, namespace)
        })
    }

    async fn photo_clustering_states(
        &self,
        kind: DetectionKind,
    ) -> StorageResult<Vec<ClusteringState>> {
        let (_schema, conn) = self.reader().await?;
        crate::repo::photo_clustering::states(&conn, kind).await
    }

    async fn apply_photo_cluster_plan(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        plan: &ClusterPlan,
    ) -> StorageResult<()> {
        // Serial: a correction made meanwhile must not be overwritten by a
        // plan read before it.
        transact!(self, Lane::Serial, |conn| repo::apply_plan(
            conn, library, kind, plan
        ))
    }

    async fn photo_clusters(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        include_hidden: bool,
    ) -> StorageResult<Vec<PhotoCluster>> {
        let (_schema, conn) = self.reader().await?;
        repo::clusters(&conn, library, Some(kind), None, include_hidden).await
    }

    async fn photo_cluster(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
    ) -> StorageResult<Option<PhotoCluster>> {
        let (_schema, conn) = self.reader().await?;
        repo::cluster(&conn, library, cluster).await
    }

    async fn photo_cluster_assets(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        limit: u32,
        offset: u32,
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::cluster_assets(&conn, library, cluster, limit, offset).await
    }

    async fn photo_detections_of(
        &self,
        library: LibraryId,
        work: WorkId,
    ) -> StorageResult<Vec<PhotoDetection>> {
        let (_schema, conn) = self.reader().await?;
        repo::detections_of(&conn, library, work).await
    }

    async fn rename_photo_cluster(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        name: Option<&str>,
    ) -> StorageResult<PhotoCluster> {
        transact!(self, Lane::Serial, |conn| repo::rename_cluster(
            conn, library, cluster, name
        ))
    }

    async fn set_photo_cluster_hidden(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        hidden: bool,
    ) -> StorageResult<PhotoCluster> {
        transact!(self, Lane::Serial, |conn| repo::set_cluster_hidden(
            conn, library, cluster, hidden
        ))
    }

    async fn merge_photo_clusters(
        &self,
        library: LibraryId,
        target: PhotoClusterId,
        sources: &[PhotoClusterId],
    ) -> StorageResult<PhotoCluster> {
        transact!(self, Lane::Serial, |conn| repo::merge_clusters(
            conn, library, target, sources
        ))
    }

    async fn split_photo_cluster(
        &self,
        library: LibraryId,
        detections: &[PhotoDetectionId],
    ) -> StorageResult<PhotoCluster> {
        transact!(self, Lane::Serial, |conn| repo::split_cluster(
            conn, library, detections
        ))
    }

    async fn reject_photo_detection(
        &self,
        library: LibraryId,
        detection: PhotoDetectionId,
    ) -> StorageResult<PhotoDetection> {
        transact!(self, Lane::Serial, |conn| repo::reject_detection(
            conn, library, detection
        ))
    }

    async fn assign_photo_detection(
        &self,
        library: LibraryId,
        detection: PhotoDetectionId,
        cluster: PhotoClusterId,
    ) -> StorageResult<PhotoDetection> {
        transact!(self, Lane::Serial, |conn| repo::assign_detection(
            conn, library, detection, cluster
        ))
    }

    async fn photo_places(&self, library: LibraryId) -> StorageResult<Vec<PhotoPlace>> {
        let (_schema, conn) = self.reader().await?;
        repo::places(&conn, library).await
    }

    async fn photo_place_of(
        &self,
        library: LibraryId,
        work: WorkId,
    ) -> StorageResult<Vec<(u32, String)>> {
        let (_schema, conn) = self.reader().await?;
        repo::place_of(&conn, library, work).await
    }

    async fn photo_place_assets(
        &self,
        library: LibraryId,
        place: TagId,
        limit: u32,
        offset: u32,
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::place_assets(&conn, library, place, limit, offset).await
    }

    async fn photo_map_points(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoMapPoint>> {
        let (_schema, conn) = self.reader().await?;
        repo::map_points(&conn, library, limit).await
    }

    async fn photo_duplicate_pairs(&self, library: LibraryId) -> StorageResult<Vec<DuplicatePair>> {
        let (_schema, conn) = self.reader().await?;
        crate::repo::photo_duplicates::pairs(&conn, library).await
    }

    async fn photo_duplicate_dismissals(
        &self,
        library: LibraryId,
    ) -> StorageResult<Vec<(WorkId, WorkId)>> {
        let (_schema, conn) = self.reader().await?;
        repo::dismissals(&conn, library).await
    }

    async fn dismiss_photo_duplicates(
        &self,
        library: LibraryId,
        works: &[WorkId],
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::dismiss(
            conn, library, works
        ))
    }
}
