// SPDX-License-Identifier: AGPL-3.0-only

//! What Photos' models can do on this server, and how far they've got: an
//! owner's own progress, so an empty People page can say whether faces
//! are still being found or can't be here at all, and each pinned model as
//! an administrator has it, downloading or not.

use std::sync::Arc;

use async_graphql::{Context, Enum, ErrorExtensions, Object, SimpleObject};
use async_trait::async_trait;
use noflex_storage::{Storage, error::StorageError, photo_intelligence::AnalysisSlot};

use crate::{
    access,
    error::{ClientError, gql_err},
};

/// One kind of analysis, as the server runs it in a slot of its own.
#[derive(Enum, Copy, Clone, Debug, PartialEq, Eq)]
pub enum PhotoAnalysisKind {
    /// Search by what a photo shows.
    Semantic,
    /// Faces, grouped into people.
    Faces,
    /// Pets, grouped into each animal.
    Pets,
    /// Text read from the picture.
    Text,
    /// Labels for what's in it (dog, beach, document).
    Labels,
    /// The place a photo with a position was taken.
    Places,
    /// The perceptual hash that finds duplicates.
    Duplicates,
    /// What music sounds like: radios and search by sound, moods and styles.
    /// Not a Photos analysis: music's model is listed beside Photos' so an
    /// administrator finds every model in one place, and no photo is
    /// analysed for it.
    Music,
}

impl PhotoAnalysisKind {
    pub const ALL: [Self; 7] = [
        Self::Semantic,
        Self::Faces,
        Self::Pets,
        Self::Text,
        Self::Labels,
        Self::Places,
        Self::Duplicates,
    ];

    /// The slot it fills in `photo_analysis`.
    pub fn slot(self) -> &'static str {
        match self {
            Self::Semantic => "semantic",
            Self::Faces => "faces",
            Self::Pets => "pets",
            Self::Text => "ocr",
            Self::Labels => "labels",
            Self::Places => "places",
            Self::Duplicates => "hash",
            Self::Music => "music",
        }
    }
}

/// One slot as the analysis worker finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisModel {
    pub kind: PhotoAnalysisKind,
    /// What it runs, or `None` when it can't run here.
    pub model: Option<String>,
    /// Whether a model it needs is on its way.
    pub downloading: bool,
}

/// Where one of Photos' pinned models stands on this server.
#[derive(Enum, Copy, Clone, Debug, PartialEq, Eq)]
pub enum PhotoModelState {
    /// Not here yet; it downloads when Photos first needs it.
    NotDownloaded,
    Downloading,
    Ready,
    /// Its download failed; `error` says why. It's tried again later, or
    /// when an administrator asks.
    Failed,
    /// Not here, and it won't download by itself: downloading is off
    /// (`models.download`), or its terms wait for an administrator to
    /// accept them.
    Disabled,
}

/// One of Photos' pinned models. Administrator only.
#[derive(SimpleObject, Debug, Clone, PartialEq, Eq)]
pub struct PhotoAnalysisModel {
    /// The pinned directory, which names the model.
    pub name: String,
    /// What it's used for.
    pub kinds: Vec<PhotoAnalysisKind>,
    /// Its license, as pinned.
    pub license: String,
    /// Where it comes from, for people to read.
    pub source: String,
    /// Whether its terms keep it from downloading until an administrator
    /// accepts them (`downloadPhotoAnalysisModel`).
    pub needs_acceptance: bool,
    /// Whether an administrator accepted them.
    pub accepted: bool,
    pub state: PhotoModelState,
    /// Bytes downloaded so far, while `DOWNLOADING`.
    pub downloaded_bytes: u64,
    /// The model's size while `DOWNLOADING`, when its host said.
    pub total_bytes: Option<u64>,
    /// Its files' size on disk once `READY`.
    pub size_bytes: Option<u64>,
    /// Why the last download failed, while `FAILED`.
    pub error: Option<String>,
    /// Whether the server can download it; a gazetteer comes only with
    /// the server's assets.
    pub downloadable: bool,
}

/// Why `downloadPhotoAnalysisModel` was refused.
#[derive(Debug, thiserror::Error)]
pub enum PhotoModelError {
    #[error("no model is pinned by that name")]
    NotFound,
    #[error("that model comes only with the server's assets")]
    NotDownloadable,
    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl ClientError for PhotoModelError {
    fn into_client_error(self) -> async_graphql::Error {
        match self {
            Self::NotFound => async_graphql::Error::new(self.to_string())
                .extend_with(|_, e| e.set("code", "NOT_FOUND")),
            Self::NotDownloadable => async_graphql::Error::new(self.to_string())
                .extend_with(|_, e| e.set("code", "NOT_DOWNLOADABLE")),
            Self::Storage(e) => e.into_client_error(),
        }
    }
}

/// Which of Photos' models the server has in place, as its worker sees
/// them; the server implements it.
#[async_trait]
pub trait PhotoAnalysisModels: Send + Sync {
    /// Every kind, in [`PhotoAnalysisKind::ALL`]'s order.
    fn models(&self) -> Vec<AnalysisModel>;
    /// Every pinned model Photos runs, in pin order.
    fn pinned(&self) -> Vec<PhotoAnalysisModel>;
    /// Download `name` now, accepting its terms where they need that, or
    /// try a failed download again.
    async fn download(&self, name: &str) -> Result<(), PhotoModelError>;
}

/// How far one kind of analysis has got through the caller's library.
#[derive(SimpleObject)]
pub struct PhotoAnalysisProgress {
    pub kind: PhotoAnalysisKind,
    /// Whether the server can run it; when it can't, nothing waits for it
    /// and nothing will be found.
    pub available: bool,
    /// Photos it has been through.
    pub analysed: u64,
    /// Photos it couldn't read; they wait for another model.
    pub failed: u64,
    /// Photos still to go through, those just uploaded included.
    pub pending: u64,
    /// Whether it can't run yet because its model is downloading.
    pub downloading: bool,
}

/// The server's worker, or `None` on a server without one.
pub(crate) fn source(ctx: &Context<'_>) -> Option<Arc<dyn PhotoAnalysisModels>> {
    ctx.data_opt::<Arc<dyn PhotoAnalysisModels>>().cloned()
}

fn models(ctx: &Context<'_>) -> Vec<AnalysisModel> {
    match ctx.data_opt::<Arc<dyn PhotoAnalysisModels>>() {
        Some(source) => source.models(),
        // A server without a worker analyses nothing.
        None => PhotoAnalysisKind::ALL
            .into_iter()
            .map(|kind| AnalysisModel {
                kind,
                model: None,
                downloading: false,
            })
            .collect(),
    }
}

#[derive(Default)]
pub struct PhotoAnalysisQuery;

#[Object]
impl PhotoAnalysisQuery {
    /// What the server's models can find in the caller's photos and how far
    /// each has got, in a fixed order. Empty without a library.
    async fn photo_analysis(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<PhotoAnalysisProgress>> {
        let user = access::user(ctx)?;
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let Some(library) = storage.photo_library_of(user).await.map_err(gql_err)? else {
            return Ok(Vec::new());
        };
        let models = models(ctx);
        let running: Vec<AnalysisSlot> = models
            .iter()
            .filter_map(|m| {
                m.model.as_ref().map(|model| AnalysisSlot {
                    slot: m.kind.slot().to_string(),
                    model: model.clone(),
                })
            })
            .collect();
        let progress = storage
            .photo_analysis_progress(library.library_id, &running)
            .await
            .map_err(gql_err)?;
        Ok(models
            .into_iter()
            .map(|m| {
                let counts = progress.iter().find(|p| p.slot == m.kind.slot());
                PhotoAnalysisProgress {
                    kind: m.kind,
                    available: m.model.is_some(),
                    analysed: counts.map_or(0, |p| p.analysed),
                    failed: counts.map_or(0, |p| p.failed),
                    pending: counts.map_or(0, |p| p.pending),
                    downloading: m.downloading,
                }
            })
            .collect())
    }

    /// The models Photos runs, and music's sound model (kind `MUSIC`), each
    /// as it stands on this server: what `photoAnalysisModels` subscribes
    /// to. Administrator only.
    async fn photo_analysis_models(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<PhotoAnalysisModel>> {
        access::require_admin(ctx)?;
        Ok(source(ctx).map(|s| s.pinned()).unwrap_or_default())
    }
}

#[derive(Default)]
pub struct PhotoAnalysisMutation;

#[Object]
impl PhotoAnalysisMutation {
    /// Download one of Photos' models, or music's, now, whether or not
    /// anything needs it yet or `models.download` is on, or try a failed
    /// download again.
    /// For a model whose terms need it, this accepts them for the server.
    /// Administrator only.
    async fn download_photo_analysis_model(
        &self,
        ctx: &Context<'_>,
        name: String,
    ) -> async_graphql::Result<PhotoAnalysisModel> {
        access::require_admin(ctx)?;
        let source = source(ctx).ok_or_else(|| PhotoModelError::NotFound.into_client_error())?;
        source.download(&name).await.map_err(gql_err)?;
        source
            .pinned()
            .into_iter()
            .find(|model| model.name == name)
            .ok_or_else(|| PhotoModelError::NotFound.into_client_error())
    }
}
