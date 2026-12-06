// SPDX-License-Identifier: AGPL-3.0-only

//! What Photos' models can do on this server, and how far they've got: an
//! owner's own progress, so an empty People page can say whether faces
//! are still being found or can't be here at all, and the models an
//! administrator has in place.

use std::sync::Arc;

use async_graphql::{Context, Enum, Object, SimpleObject};
use noflex_storage::{Storage, photo_intelligence::AnalysisSlot};

use crate::{access, error::gql_err};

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
        }
    }
}

/// One slot as the analysis worker finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisModel {
    pub kind: PhotoAnalysisKind,
    /// What it runs, or `None` when it can't run here.
    pub model: Option<String>,
    /// Files it needs that aren't in the assets directory, relative to it.
    pub missing: Vec<String>,
}

/// Which of Photos' models the server has in place, as its worker sees
/// them; the server implements it.
pub trait PhotoAnalysisModels: Send + Sync {
    /// Every kind, in [`PhotoAnalysisKind::ALL`]'s order.
    fn models(&self) -> Vec<AnalysisModel>;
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
}

/// One kind of analysis as the server has it. Administrator only.
#[derive(SimpleObject)]
pub struct PhotoAnalysisModel {
    pub kind: PhotoAnalysisKind,
    pub available: bool,
    /// The model in place, by the pinned directories it runs from.
    pub model: Option<String>,
    /// Files it needs that aren't in the plugins' assets directory,
    /// relative to it: what `cargo xtask model-fetch` or the bundle adds.
    pub missing: Vec<String>,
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
                missing: Vec::new(),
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
                }
            })
            .collect())
    }

    /// The models Photos runs on this server, and what each that can't run
    /// is missing. Administrator only.
    async fn photo_analysis_models(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<PhotoAnalysisModel>> {
        access::require_admin(ctx)?;
        Ok(models(ctx)
            .into_iter()
            .map(|m| PhotoAnalysisModel {
                kind: m.kind,
                available: m.model.is_some(),
                model: m.model,
                missing: m.missing,
            })
            .collect())
    }
}
