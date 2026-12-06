// SPDX-License-Identifier: AGPL-3.0-only

//! What the server's models make of a Photos library: semantic vectors,
//! faces and pets and the people and pets they're grouped into, text read
//! from pictures, labels, places and near-duplicates.
//!
//! Everything here belongs to one library and is read through it: every
//! method takes the library it reads, and a row of another library is as
//! good as missing. Only the library's owner reaches these, administrators
//! included, as with the photos themselves.

use async_graphql::{Enum, SimpleObject};
use async_trait::async_trait;
use noflex_core::{LibraryId, PhotoClusterId, PhotoDetectionId, TagId, WorkId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{
    StorageResult,
    photos::{PhotoAsset, PhotoLocation},
};

/// The tag namespace of the places photos were taken, nested country, then
/// region, then city.
pub const PLACE_TAG_NAMESPACE: &str = "place";

/// The tag namespace of what a photo shows or is (a dog, a screenshot).
pub const PHOTO_LABEL_TAG_NAMESPACE: &str = "photo_label";

/// Namespaces only Photos writes. They name what's in someone's photos, so
/// they're read only through their own library, never in tag listings.
pub const PHOTO_TAG_NAMESPACES: &[&str] = &[PLACE_TAG_NAMESPACE, PHOTO_LABEL_TAG_NAMESPACE];

/// The analysis slot that names where a photo was taken, from its location:
/// a change of location clears what it found, and it runs again.
pub const PLACES_SLOT: &str = "places";

/// The `embeddings.target_kind` of a whole photo's vector.
pub const PHOTO_EMBEDDING_TARGET: &str = "photo";

/// The `embeddings.target_kind` of a face's or pet's vector.
pub const DETECTION_EMBEDDING_TARGET: &str = "detection";

/// Perceptual hashes this many bits apart or fewer are one picture.
pub const DUPLICATE_HASH_BITS: u32 = 6;

/// Semantic vectors this alike are one shot taken twice. Two official
/// portraits of one person years apart, same pose and backdrop, measure 0.95.
pub const DUPLICATE_COSINE: f32 = 0.97;

/// How far apart in time two shots of one moment can be.
pub const DUPLICATE_MOMENT: time::Duration = time::Duration::minutes(30);

/// Two photos that look alike, lower id first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DuplicatePair {
    pub a: WorkId,
    pub b: WorkId,
    /// The same picture, by perceptual hash, rather than one moment shot
    /// twice.
    pub same_picture: bool,
}

/// A model that analyses photos, and the version of it in use. A photo
/// analysed by another model in the slot is analysed again.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AnalysisSlot {
    /// What the slot does: `semantic`, `faces`, `pets`, `ocr`, `labels`,
    /// `places`, `hash`.
    pub slot: String,
    /// The model filling it, as it names its vectors.
    pub model: String,
}

/// A photo with work left for some of its slots.
#[derive(Debug, Clone)]
pub struct PendingAnalysis {
    pub asset: PhotoAsset,
    /// The slots, of those asked about, the photo hasn't been analysed by
    /// with their current model.
    pub slots: Vec<String>,
}

/// What a face or a pet is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum DetectionKind {
    Face,
    Pet,
}

impl DetectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Face => "face",
            Self::Pet => "pet",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "face" => Some(Self::Face),
            "pet" => Some(Self::Pet),
            _ => None,
        }
    }
}

/// A box on the upright picture, each edge a fraction of its side.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, SimpleObject)]
pub struct NormalizedBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl NormalizedBox {
    /// Intersection over union, 0 for boxes that don't meet.
    pub fn iou(&self, other: &Self) -> f32 {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        let overlap = (right - left).max(0.0) * (bottom - top).max(0.0);
        let union = self.width * self.height + other.width * other.height - overlap;
        if union <= 0.0 { 0.0 } else { overlap / union }
    }
}

/// A face or pet a detector found, with the vector that tells it apart.
#[derive(Debug, Clone, PartialEq)]
pub struct NewDetection {
    pub id: PhotoDetectionId,
    pub kind: DetectionKind,
    pub bbox: NormalizedBox,
    /// A face's eyes, nose and mouth corners, as fractions like `bbox`.
    pub landmarks: Vec<[f32; 2]>,
    /// The detector's confidence.
    pub score: f32,
    /// How usable it is for telling who it is, from 0 to 1: small, blurred or
    /// turned-away faces score low and never found a cluster on their own.
    pub quality: f32,
    /// A pet's species (`dog`, `cat`).
    pub label: Option<String>,
    pub vector: Vec<f32>,
}

/// A place a photo was taken, outermost first in [`AnalysisRecord::places`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceTag {
    /// Stable across gazetteer updates: `FR`, `FR.11`, `geonames:2988507`.
    pub slug: String,
    pub display: String,
}

/// A slot's outcome for one photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotOutcome {
    Analysed,
    /// The model couldn't read it; it isn't tried again until the model
    /// changes.
    Failed,
}

/// Everything one pass over a photo found, written at once. A `None`
/// field leaves what the photo had; `Some` replaces it.
#[derive(Debug, Clone, Default)]
pub struct AnalysisRecord {
    pub work_id: WorkId,
    pub slots: Vec<(AnalysisSlot, SlotOutcome)>,
    /// The whole picture's semantic vector, under the slot's model.
    pub semantic: Option<(AnalysisSlot, Vec<f32>)>,
    /// Faces found, replacing the photo's faces, under the slot's model. A
    /// new face where an old one was keeps its person and corrections.
    pub faces: Option<(AnalysisSlot, Vec<NewDetection>)>,
    pub pets: Option<(AnalysisSlot, Vec<NewDetection>)>,
    /// Text read from the picture.
    pub text: Option<String>,
    /// Slugs of `photo_label` tags, with their display names.
    pub labels: Option<Vec<(String, String)>>,
    /// Outermost first; each the parent of the next.
    pub places: Option<Vec<PlaceTag>>,
    /// Where the photo was when the [`PLACES_SLOT`] ran. If it has been moved
    /// since, `places` and that slot's outcome are dropped, so it runs again.
    pub located: Option<PhotoLocation>,
    /// A 64-bit perceptual hash of the picture.
    pub phash: Option<u64>,
}

/// A detection's vector and where it stands, for clustering.
#[derive(Debug, Clone, PartialEq)]
pub struct DetectionVector {
    pub id: PhotoDetectionId,
    pub work_id: WorkId,
    pub cluster_id: Option<PhotoClusterId>,
    /// Put where it is by its owner, so nothing automatic moves it.
    pub by_user: bool,
    pub quality: f32,
    pub vector: Vec<f32>,
    /// Clusters its owner said it isn't.
    pub rejected: Vec<PhotoClusterId>,
}

/// A person or a pet: the detections taken to be one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoCluster {
    pub id: PhotoClusterId,
    #[graphql(skip)]
    pub library_id: LibraryId,
    pub kind: DetectionKind,
    /// What the owner called them; null until they do.
    pub name: Option<String>,
    pub hidden: bool,
    /// Whether the owner has named, merged, split or hidden it, after which
    /// reclustering never dissolves it.
    pub confirmed: bool,
    /// Photos it's in, trashed ones aside.
    pub asset_count: u32,
    /// The detection shown for it.
    pub cover: Option<PhotoDetection>,
}

/// A face or a pet in one photo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PhotoDetection {
    pub id: PhotoDetectionId,
    pub work_id: WorkId,
    pub kind: DetectionKind,
    #[graphql(name = "box")]
    pub bbox: NormalizedBox,
    pub quality: f32,
    pub label: Option<String>,
    pub cluster_id: Option<PhotoClusterId>,
}

#[async_graphql::ComplexObject]
impl PhotoDetection {
    /// The photo it's in, for drawing it cut from the photo's thumbnail. A
    /// detection only ever reaches its photo's owner.
    async fn asset(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<PhotoAsset>> {
        let storage = ctx.data::<std::sync::Arc<dyn crate::Storage>>()?;
        storage.get_photo_asset(self.work_id).await.map_err(|e| {
            tracing::error!(error = %e, "reading a detection's photo failed");
            async_graphql::Error::new("internal server error")
        })
    }
}

/// What a clustering pass decided for one kind in one library.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClusterPlan {
    /// New clusters to make, each with the detections that found them.
    pub create: Vec<(PhotoClusterId, Vec<PhotoDetectionId>)>,
    /// Detections to move into an existing cluster.
    pub assign: Vec<(PhotoDetectionId, PhotoClusterId)>,
    /// Detections the pass looked at, which no pass but a full one looks at
    /// again unless something new comes near them.
    pub considered: Vec<PhotoDetectionId>,
    /// Clusters' centroids as the pass leaves them. Each is written only if
    /// the cluster's centroid is still the one the pass read; a cluster
    /// that gains or loses a detection without one here is left to
    /// [`PhotoIntelligenceStorage::refresh_photo_cluster_centroids`].
    pub centroids: Vec<ClusterCentroid>,
    /// Set for a pass over every detection.
    pub full: Option<FullPass>,
}

/// A clustering pass over every detection of a kind in a library.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FullPass {
    /// The last detection it read, in id order: those after it came since,
    /// and are still new.
    pub through: PhotoDetectionId,
    pub at: OffsetDateTime,
}

/// A cluster's centroid, kept as the sum of its members' vectors so a new
/// member is added in without reading the others.
#[derive(Debug, Clone, PartialEq)]
pub struct ClusterCentroid {
    pub cluster: PhotoClusterId,
    pub sum: Vec<f32>,
    pub members: u32,
}

/// Which of a library's detections a page reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectionPool {
    /// In no cluster and placed by no one, and not yet considered by a
    /// clustering pass.
    New,
    /// In no cluster and placed by no one, considered already: what no
    /// group took.
    Unplaced,
}

/// Where a library's people or pets stand with regrouping from scratch.
#[derive(Debug, Clone, PartialEq)]
pub struct ClusteringState {
    pub library: LibraryId,
    /// When they were last regrouped from scratch.
    pub full_at: Option<OffsetDateTime>,
    /// Detections in no cluster and placed by no one now.
    pub unplaced: u32,
    /// As many as there were right after that.
    pub unplaced_at_full: u32,
}

/// Where one photo was taken, as the gazetteer names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoAssetPlace {
    /// The most particular place known: its city, else its region, else
    /// its country.
    pub name: String,
    /// The region it's in; null when unknown or when it's the place itself.
    pub region: Option<String>,
    /// The country it's in; null when unknown or when it's the place itself.
    pub country: Option<String>,
}

impl PhotoAssetPlace {
    /// From the place names a photo is tagged with, by level (0 a country,
    /// 1 a region, 2 a city); `None` when it has none.
    pub fn from_levels(names: &[(u32, String)]) -> Option<Self> {
        let at = |level| {
            names
                .iter()
                .find(|(l, _)| *l == level)
                .map(|(_, name)| name.clone())
        };
        let (city, region, country) = (at(2), at(1), at(0));
        let name = city
            .clone()
            .or_else(|| region.clone())
            .or_else(|| country.clone())?;
        Some(Self {
            region: region.filter(|_| city.is_some()),
            country: country.filter(|_| city.is_some() || at(1).is_some()),
            name,
        })
    }
}

/// A place photos were taken, with how many.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PhotoPlace {
    pub tag_id: TagId,
    pub name: String,
    /// The place it's in; null for a country.
    pub parent_id: Option<TagId>,
    /// 0 a country, 1 a region, 2 a city.
    pub level: u32,
    pub asset_count: u32,
    /// Its most recent photo.
    pub cover_id: WorkId,
}

#[async_graphql::ComplexObject]
impl PhotoPlace {
    /// Its most recent photo, as a cover. A place only ever reaches the
    /// owner of the photos taken there.
    async fn cover(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<PhotoAsset>> {
        let storage = ctx.data::<std::sync::Arc<dyn crate::Storage>>()?;
        storage.get_photo_asset(self.cover_id).await.map_err(|e| {
            tracing::error!(error = %e, "reading a place's cover failed");
            async_graphql::Error::new("internal server error")
        })
    }
}

/// A photo's position, for a map.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, SimpleObject)]
pub struct PhotoMapPoint {
    pub work_id: WorkId,
    pub latitude: f64,
    pub longitude: f64,
}

/// A photo the lexical side of a search found, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct PhotoTextHit {
    pub work_id: WorkId,
    /// `text`, `place`, `label`, `person`, `pet`, `camera`.
    pub field: &'static str,
}

/// The parts of a photo search, read once per query.
#[derive(Debug, Clone, Default)]
pub struct PhotoSearchQuery {
    /// Quoted words for full-text search, built from the query.
    pub words: String,
    /// The query as typed, lowercased, for matching names.
    pub text: String,
    /// The query's semantic vector, with its model's namespace.
    pub vector: Option<(String, Vec<f32>)>,
    /// Taken within, when the query names a time.
    pub taken_between: Option<(OffsetDateTime, OffsetDateTime)>,
    pub limit: u32,
}

/// The ranked lists a photo search fuses, each best first.
#[derive(Debug, Clone, Default)]
pub struct PhotoSearchLists {
    /// By meaning, with each photo's similarity.
    pub semantic: Vec<(WorkId, f32)>,
    /// Text read from the picture.
    pub text: Vec<WorkId>,
    /// Places, labels, people, pets and cameras the query names.
    pub named: Vec<PhotoTextHit>,
    /// Taken in the time the query names.
    pub dated: Vec<WorkId>,
}

/// How far one slot's current model has got through a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotProgress {
    pub slot: String,
    /// Analysed by the slot's current model.
    pub analysed: u64,
    /// The current model couldn't read them; they wait for another.
    pub failed: u64,
    /// Still to analyse, those not yet pictured included.
    pub pending: u64,
}

/// A set of photos that look alike.
#[derive(Debug, Clone, PartialEq)]
pub struct DuplicateGroup {
    /// Whether they're the same picture (perceptual hash) or only close
    /// (semantic, taken near the same time).
    pub exact: bool,
    pub work_ids: Vec<WorkId>,
}

/// The analysis side of the store, for each user's own Photos library.
#[async_trait]
pub trait PhotoIntelligenceStorage: Send + Sync {
    /// Up to `limit` stills with a preview that `slots` haven't all analysed
    /// with their current model, most recently uploaded first, from just
    /// after `after` when it's given, so a pass can step past those it's
    /// putting off. Trashed photos wait until they're restored.
    async fn photo_analysis_pending(
        &self,
        slots: &[AnalysisSlot],
        limit: u32,
        after: Option<WorkId>,
    ) -> StorageResult<Vec<PendingAnalysis>>;

    /// How far each of `slots` has got through `library`'s stills, in the
    /// order given, counting what [`photo_analysis_pending`] would pick up.
    ///
    /// [`photo_analysis_pending`]: Self::photo_analysis_pending
    async fn photo_analysis_progress(
        &self,
        library: LibraryId,
        slots: &[AnalysisSlot],
    ) -> StorageResult<Vec<SlotProgress>>;

    /// Write what a pass over `record.work_id` found, all at once. A photo
    /// that's gone is [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn record_photo_analysis(&self, record: &AnalysisRecord) -> StorageResult<()>;

    /// Drop vectors whose photo or detection is gone, returning how many.
    async fn prune_photo_vectors(&self) -> StorageResult<u64>;

    /// Photos in `library`, trashed ones aside, nearest `vector` under
    /// `namespace` first, with their cosine similarity.
    async fn photo_nearest(
        &self,
        library: LibraryId,
        namespace: &str,
        vector: &[f32],
        limit: u32,
    ) -> StorageResult<Vec<(WorkId, f32)>>;

    /// The ranked lists `query` finds in `library`, for fusing.
    async fn photo_search_lists(
        &self,
        library: LibraryId,
        query: &PhotoSearchQuery,
    ) -> StorageResult<PhotoSearchLists>;

    /// `ids` that are photos in `library`, in the order given; the others,
    /// and trashed and locked ones, are left out.
    async fn photo_assets_in(
        &self,
        library: LibraryId,
        ids: &[WorkId],
    ) -> StorageResult<Vec<PhotoAsset>>;

    /// Every detection of `kind` in `library` with its vector under
    /// `namespace`, for clustering. Trashed photos' are left out.
    async fn photo_detection_vectors(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
    ) -> StorageResult<Vec<DetectionVector>>;

    /// Libraries with detections of `kind` no clustering pass has
    /// considered yet ([`DetectionPool::New`]).
    async fn photo_libraries_unclustered(
        &self,
        kind: DetectionKind,
    ) -> StorageResult<Vec<LibraryId>>;

    /// Up to `limit` of `library`'s detections of `kind` in `pool`, with
    /// their vectors under `namespace`, in id order after `after`. Trashed
    /// and locked photos' are left out.
    async fn photo_detection_vector_page(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
        pool: DetectionPool,
        after: Option<PhotoDetectionId>,
        limit: u32,
    ) -> StorageResult<Vec<DetectionVector>>;

    /// Every cluster of `kind` in `library` with its centroid under
    /// `namespace`, worked out again first for those whose members changed
    /// by hand, or whose centroid was found by another model.
    async fn refresh_photo_cluster_centroids(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
    ) -> StorageResult<Vec<ClusterCentroid>>;

    /// Every library with detections of `kind`, and how regrouping them
    /// from scratch stands.
    async fn photo_clustering_states(
        &self,
        kind: DetectionKind,
    ) -> StorageResult<Vec<ClusteringState>>;

    /// Carry out a clustering pass's plan. Detections placed by their owner,
    /// and confirmed clusters, are left as they are whatever it says; an
    /// unconfirmed cluster left with nothing in it goes. A full pass marks
    /// every detection it read considered and records when it ran.
    async fn apply_photo_cluster_plan(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        plan: &ClusterPlan,
    ) -> StorageResult<()>;

    /// `library`'s people or pets with a photo, most photographed first.
    async fn photo_clusters(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        include_hidden: bool,
    ) -> StorageResult<Vec<PhotoCluster>>;

    async fn photo_cluster(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
    ) -> StorageResult<Option<PhotoCluster>>;

    /// The photos `cluster` is in, newest first, `offset` of them on.
    async fn photo_cluster_assets(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        limit: u32,
        offset: u32,
    ) -> StorageResult<Vec<PhotoAsset>>;

    /// The faces and pets found in one photo.
    async fn photo_detections_of(
        &self,
        library: LibraryId,
        work: WorkId,
    ) -> StorageResult<Vec<PhotoDetection>>;

    /// Name a cluster, or with `None` unname it; either confirms it.
    async fn rename_photo_cluster(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        name: Option<&str>,
    ) -> StorageResult<PhotoCluster>;

    /// Hide or show a cluster; either confirms it.
    async fn set_photo_cluster_hidden(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        hidden: bool,
    ) -> StorageResult<PhotoCluster>;

    /// Move every detection of `sources` into `target`, which is confirmed,
    /// and delete them. Every cluster must be in `library` and of one kind.
    async fn merge_photo_clusters(
        &self,
        library: LibraryId,
        target: PhotoClusterId,
        sources: &[PhotoClusterId],
    ) -> StorageResult<PhotoCluster>;

    /// Move `detections` into a new confirmed cluster, placed by their
    /// owner. They must be in `library` and of one kind.
    async fn split_photo_cluster(
        &self,
        library: LibraryId,
        detections: &[PhotoDetectionId],
    ) -> StorageResult<PhotoCluster>;

    /// Take a detection out of its cluster for good: it's never put back
    /// there, and its owner placed it, so only they move it again.
    async fn reject_photo_detection(
        &self,
        library: LibraryId,
        detection: PhotoDetectionId,
    ) -> StorageResult<PhotoDetection>;

    /// Put a detection in `cluster`, placed by its owner.
    async fn assign_photo_detection(
        &self,
        library: LibraryId,
        detection: PhotoDetectionId,
        cluster: PhotoClusterId,
    ) -> StorageResult<PhotoDetection>;

    /// Every place `library`'s photos were taken, outermost first.
    async fn photo_places(&self, library: LibraryId) -> StorageResult<Vec<PhotoPlace>>;

    /// The place names `work` is tagged with, as (level, name): 0 a
    /// country, 1 a region, 2 a city. Nothing for a locked photo.
    async fn photo_place_of(
        &self,
        library: LibraryId,
        work: WorkId,
    ) -> StorageResult<Vec<(u32, String)>>;

    /// Photos taken in `place` or anywhere within it, newest first,
    /// `offset` of them on.
    async fn photo_place_assets(
        &self,
        library: LibraryId,
        place: TagId,
        limit: u32,
        offset: u32,
    ) -> StorageResult<Vec<PhotoAsset>>;

    /// Where `library`'s photos with a position were taken, newest first.
    async fn photo_map_points(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoMapPoint>>;

    /// `library`'s look-alike pairs: perceptual hashes at most
    /// [`DUPLICATE_HASH_BITS`] apart, or semantic vectors at least
    /// [`DUPLICATE_COSINE`] alike taken within [`DUPLICATE_MOMENT`] of each
    /// other. They're found as each photo's analysis is recorded, so this
    /// reads no vectors. Pairs with a photo that isn't listed (trashed,
    /// locked, or a burst's frame behind its cover) and pairs the owner
    /// dismissed are left out.
    async fn photo_duplicate_pairs(&self, library: LibraryId) -> StorageResult<Vec<DuplicatePair>>;

    /// Pairs the owner said aren't duplicates.
    async fn photo_duplicate_dismissals(
        &self,
        library: LibraryId,
    ) -> StorageResult<Vec<(WorkId, WorkId)>>;

    /// Record that none of `works` duplicate each other.
    async fn dismiss_photo_duplicates(
        &self,
        library: LibraryId,
        works: &[WorkId],
    ) -> StorageResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photos_place_is_its_most_particular_name() {
        let named = |pairs: &[(u32, &str)]| {
            PhotoAssetPlace::from_levels(
                &pairs
                    .iter()
                    .map(|(l, n)| (*l, (*n).to_string()))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            named(&[(0, "Japan"), (1, "Kyoto"), (2, "Kyoto")]),
            Some(PhotoAssetPlace {
                name: "Kyoto".into(),
                region: Some("Kyoto".into()),
                country: Some("Japan".into()),
            })
        );
        assert_eq!(
            named(&[(0, "Nepal"), (1, "Koshi")]),
            Some(PhotoAssetPlace {
                name: "Koshi".into(),
                region: None,
                country: Some("Nepal".into()),
            })
        );
        assert_eq!(
            named(&[(0, "Iceland")]).map(|p| (p.name, p.country)),
            Some(("Iceland".into(), None))
        );
        assert_eq!(named(&[]), None);
    }
}
