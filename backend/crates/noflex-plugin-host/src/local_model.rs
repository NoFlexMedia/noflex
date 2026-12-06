// SPDX-License-Identifier: AGPL-3.0-only
//
// An ONNX embedding model an administrator chose over an embedder plugin's
// built-in one. The plugin still tokenizes and the host still runs the graph;
// what changes is which files, prompts and pooling. A plugin opts in with
// `[embedding] custom_models = true`, and the host hands it the model as the
// reserved `[embedding_model]` table of its config (docs/PLUGINS.md).
//
// Custom models live in the models directory, writable and apart from the
// read-only assets a release ships, and plugins reach them as asset names under
// `models/`.

use std::path::{Path, PathBuf};

use noflex_storage::domain::{EmbeddingPooling, LocalEmbeddingModel};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::manifest::EmbeddingClaim;

/// Asset names under this resolve in the models directory.
pub const MODELS_PREFIX: &str = "models/";

/// The key of a plugin's config the host writes the model under. Reserved:
/// whatever config.toml puts there is replaced.
pub(crate) const CONFIG_KEY: &str = "embedding_model";

/// Fewest and most tokens a model may be asked to embed per text.
pub const MIN_TOKENS: u32 = 16;
pub const MAX_TOKENS: u32 = 2048;

/// `[embedding_model]` as the host writes it. The guest reads the first part;
/// the host reads the rest back when it loads the plugin, so each instance
/// carries the claim and pooling of the model it was given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ConfigTable {
    /// Asset name of the ONNX graph.
    model: String,
    /// Asset name of the `tokenizer.json`.
    tokenizer: String,
    query_template: String,
    document_template: String,
    max_tokens: u32,
    /// Keep only this many leading dimensions.
    #[serde(skip_serializing_if = "Option::is_none")]
    dimensions: Option<u32>,
    pooling: EmbeddingPooling,
    namespace: String,
    model_id: String,
    /// What every vector must measure; 0 while it's being measured.
    claimed_dimensions: u32,
}

impl ConfigTable {
    pub(crate) fn new(model: &LocalEmbeddingModel) -> Self {
        let claim = claim_for(model);
        let asset = |file: &str| format!("{MODELS_PREFIX}{}/{file}", model.folder);
        Self {
            model: asset(&model.model_file),
            tokenizer: asset(&model.tokenizer_file),
            query_template: model.query_template.clone(),
            document_template: model.document_template.clone(),
            max_tokens: model.max_tokens,
            dimensions: model.truncate_dimensions,
            pooling: model.pooling,
            namespace: claim.namespace,
            model_id: claim.model_id,
            claimed_dimensions: claim.dimensions,
        }
    }

    pub(crate) fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).expect("the model table is plain data")
    }

    /// The table in a rendered config, if the host put one there.
    pub(crate) fn from_config(config_toml: &str) -> Option<Self> {
        let mut table: toml::Table = toml::from_str(config_toml).ok()?;
        table.remove(CONFIG_KEY)?.try_into().ok()
    }

    pub(crate) fn claim(&self) -> EmbeddingClaim {
        EmbeddingClaim {
            namespace: self.namespace.clone(),
            model_id: self.model_id.clone(),
            dimensions: self.claimed_dimensions,
            custom_models: false,
            purpose: crate::EmbeddingPurpose::Works,
        }
    }

    pub(crate) fn pooling(&self) -> EmbeddingPooling {
        self.pooling
    }
}

/// What `model`'s vectors are stored and searched under. Everything that
/// changes them goes into the namespace, so changing any of it reindexes.
pub fn claim_for(model: &LocalEmbeddingModel) -> EmbeddingClaim {
    let source = match (&model.repo, &model.revision) {
        (Some(repo), Some(revision)) => format!("hf:{repo}@{revision}"),
        _ => format!("folder:{}", model.folder),
    };
    let mut hash = Sha256::new();
    for part in [
        source.as_str(),
        &model.model_file,
        &model.tokenizer_file,
        &model.query_template,
        &model.document_template,
        pooling_name(model.pooling),
    ] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hash.update(model.max_tokens.to_le_bytes());
    hash.update(model.truncate_dimensions.unwrap_or(0).to_le_bytes());
    hash.update(model.dimensions.to_le_bytes());
    let id = hash.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    EmbeddingClaim {
        namespace: format!("local-{id}"),
        model_id: model.repo.clone().unwrap_or_else(|| model.folder.clone()),
        dimensions: model.dimensions,
        custom_models: false,
        purpose: crate::EmbeddingPurpose::Works,
    }
}

fn pooling_name(pooling: EmbeddingPooling) -> &'static str {
    match pooling {
        EmbeddingPooling::Auto => "auto",
        EmbeddingPooling::Mean => "mean",
        EmbeddingPooling::Cls => "cls",
    }
}

/// The file an asset `name` names: in the models directory for `models/...`,
/// through the plugins' assets for the rest. `None` when the one it needs
/// isn't configured.
pub(crate) async fn resolve_asset(
    assets: Option<&crate::Assets>,
    models_dir: Option<&Path>,
    name: &str,
) -> Option<Result<PathBuf, crate::AssetError>> {
    match name.strip_prefix(MODELS_PREFIX) {
        Some(rest) => Some(crate::resolve_under(models_dir?, rest).await),
        None => Some(assets?.resolve(name).await),
    }
}

/// Where trying a model has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, async_graphql::Enum)]
#[graphql(name = "LocalEmbeddingTrialPhase")]
pub enum TrialPhase {
    /// Loading and running it; a large model's first load takes a while.
    Testing,
    /// It passed and search now uses it.
    Saved,
    Failed,
}

/// The model being tried before search switches to it, or the last one tried
/// since the server started.
#[derive(Debug, Clone, PartialEq, Eq, async_graphql::SimpleObject)]
#[graphql(name = "LocalEmbeddingTrial")]
pub struct ModelTrial {
    /// As asked for; `dimensions` is measured once it's saved.
    pub model: LocalEmbeddingModel,
    pub phase: TrialPhase,
    /// Why it failed, for the administrator who chose it.
    pub error: Option<String>,
}

/// Why a model can't be used, in words for the administrator who chose it.
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("another model is being tested")]
    Busy,
    #[error("the embedder plugin in use can't run other models")]
    Unsupported,
    #[error("no embedder plugin is loaded")]
    NoEmbedder,
    #[error("the model didn't load or run: {0}")]
    Failed(String),
    #[error("the model's vectors are unusable: {0}")]
    Unusable(String),
    #[error(
        "the model ranked an unrelated title above a matching one; check its pooling and \
         templates"
    )]
    Implausible,
}

/// A search and two titles, one it plainly means. Any retrieval model worth
/// keeping ranks them right, and a wrong pooling or a broken export doesn't.
pub(crate) fn probe_inputs() -> Vec<crate::EmbedInput> {
    use crate::{EmbedDocument, EmbedInput};
    vec![
        EmbedInput::Query("a shark attacks swimmers at a beach town".to_string()),
        EmbedInput::Document(EmbedDocument {
            title: "Jaws".to_string(),
            text: "When a great white shark kills swimmers off Amity Island, the police \
                   chief sets out to hunt it."
                .to_string(),
        }),
        EmbedInput::Document(EmbedDocument {
            title: "Pride and Prejudice".to_string(),
            text: "Elizabeth Bennet spars with the proud Mr Darcy among the landed gentry \
                   of Regency England."
                .to_string(),
        }),
    ]
}

/// The dimensionality of `vectors`, the answer to [`probe_inputs`], once they
/// pass as a retrieval model's.
pub(crate) fn judge_probe(vectors: &[Vec<f32>]) -> Result<u32, ProbeError> {
    let [query, matching, unrelated] = vectors else {
        return Err(ProbeError::Unusable(format!(
            "{} vectors for 3 texts",
            vectors.len()
        )));
    };
    let dimensions = query.len();
    if dimensions == 0 || matching.len() != dimensions || unrelated.len() != dimensions {
        return Err(ProbeError::Unusable(
            "vectors are empty or of different lengths".to_string(),
        ));
    }
    if vectors.iter().flatten().any(|v| !v.is_finite()) {
        return Err(ProbeError::Unusable(
            "vectors hold NaN or infinity".to_string(),
        ));
    }
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let cosine = |a: &[f32], b: &[f32]| dot(a, b) / (dot(a, a).sqrt() * dot(b, b).sqrt());
    if cosine(query, matching).is_nan() {
        return Err(ProbeError::Unusable("vectors are all zero".to_string()));
    }
    tracing::info!(
        matching = cosine(query, matching),
        unrelated = cosine(query, unrelated),
        between = cosine(matching, unrelated),
        dimensions,
        "embedding: model probed"
    );
    if cosine(query, matching) <= cosine(query, unrelated) {
        return Err(ProbeError::Implausible);
    }
    u32::try_from(dimensions).map_err(|_| ProbeError::Unusable("an enormous vector".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> LocalEmbeddingModel {
        LocalEmbeddingModel {
            folder: "BAAI--bge-small-en-v1.5".to_string(),
            repo: Some("BAAI/bge-small-en-v1.5".to_string()),
            revision: Some("abc".to_string()),
            model_file: "onnx/model.onnx".to_string(),
            tokenizer_file: "tokenizer.json".to_string(),
            pooling: EmbeddingPooling::Cls,
            query_template: "q: {query}".to_string(),
            document_template: "{title}. {text}".to_string(),
            max_tokens: 512,
            truncate_dimensions: None,
            dimensions: 384,
        }
    }

    #[test]
    fn anything_that_changes_vectors_changes_the_namespace() {
        let base = claim_for(&model());
        assert!(base.namespace.starts_with("local-"));
        assert_eq!(base.model_id, "BAAI/bge-small-en-v1.5");
        assert_eq!(base.dimensions, 384);
        let changes: [fn(&mut LocalEmbeddingModel); 6] = [
            |m| m.revision = Some("def".to_string()),
            |m| m.pooling = EmbeddingPooling::Mean,
            |m| m.query_template = "{query}".to_string(),
            |m| m.max_tokens = 256,
            |m| m.truncate_dimensions = Some(256),
            |m| m.model_file = "onnx/model_quantized.onnx".to_string(),
        ];
        for change in changes {
            let mut changed = model();
            change(&mut changed);
            assert_ne!(claim_for(&changed).namespace, base.namespace);
        }
    }

    #[test]
    fn a_folder_model_is_named_by_its_folder() {
        let claim = claim_for(&LocalEmbeddingModel {
            repo: None,
            revision: None,
            ..model()
        });
        assert_eq!(claim.model_id, "BAAI--bge-small-en-v1.5");
    }

    #[test]
    fn the_config_table_round_trips_with_asset_names() {
        let table = ConfigTable::new(&model());
        let mut config = toml::Table::new();
        config.insert("other".to_string(), toml::Value::Integer(1));
        config.insert(CONFIG_KEY.to_string(), table.to_toml());
        let rendered = toml::to_string(&config).unwrap();
        let back = ConfigTable::from_config(&rendered).expect("table");
        assert_eq!(back, table);
        assert_eq!(back.model, "models/BAAI--bge-small-en-v1.5/onnx/model.onnx");
        assert_eq!(
            back.tokenizer,
            "models/BAAI--bge-small-en-v1.5/tokenizer.json"
        );
        assert_eq!(back.claim().namespace, claim_for(&model()).namespace);
        assert_eq!(ConfigTable::from_config("other = 1"), None);
    }

    #[tokio::test]
    async fn models_prefix_picks_the_models_directory() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        let models = dir.path().join("models");
        for root in [&assets, &models] {
            std::fs::create_dir_all(root.join("a")).unwrap();
            std::fs::write(root.join("a/model.onnx"), b"graph").unwrap();
        }
        let source: crate::Assets = std::sync::Arc::new(crate::AssetsDir(assets.clone()));
        let resolved = |found: Option<Result<PathBuf, crate::AssetError>>| found.unwrap().unwrap();
        assert_eq!(
            resolved(resolve_asset(Some(&source), Some(&models), "models/a/model.onnx").await),
            models.canonicalize().unwrap().join("a/model.onnx")
        );
        assert_eq!(
            resolved(resolve_asset(Some(&source), Some(&models), "a/model.onnx").await),
            assets.canonicalize().unwrap().join("a/model.onnx")
        );
        assert!(
            resolve_asset(Some(&source), None, "models/a/model.onnx")
                .await
                .is_none()
        );
    }

    #[test]
    fn probe_judges_ranking_and_shape() {
        let query = vec![1.0, 0.0];
        let near = vec![0.9, 0.1];
        let far = vec![0.0, 1.0];
        assert_eq!(
            judge_probe(&[query.clone(), near.clone(), far.clone()]).unwrap(),
            2
        );
        assert!(matches!(
            judge_probe(&[query.clone(), far.clone(), near.clone()]),
            Err(ProbeError::Implausible)
        ));
        assert!(matches!(
            judge_probe(&[query.clone(), vec![1.0], far.clone()]),
            Err(ProbeError::Unusable(_))
        ));
        assert!(matches!(
            judge_probe(&[vec![0.0, 0.0], near, far]),
            Err(ProbeError::Unusable(_))
        ));
    }
}
