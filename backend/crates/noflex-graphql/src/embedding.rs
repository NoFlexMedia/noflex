// SPDX-License-Identifier: AGPL-3.0-only
//
// Where search's embeddings come from: the local embedder's built-in model, an
// ONNX model an administrator chose (downloaded from Hugging Face or put in the
// models directory), or an OpenAI-compatible embeddings API. Where the local
// model runs is `inference`'s `search` workload. Administrator only: it decides
// where the library's text is sent and what the server spends its CPU on.

use std::sync::Arc;

use async_graphql::{Context, InputObject, Object, SimpleObject};
use noflex_plugin_host::{
    PluginRegistry, RemoteEmbedder,
    local_model::{MAX_TOKENS, MIN_TOKENS, ModelTrial},
    model_store::{HubRepo, ModelDownload, ModelFolder},
};
use noflex_storage::{
    Storage,
    domain::{EmbeddingEndpoint, EmbeddingPooling, LocalEmbeddingModel},
};

use crate::{access, error::gql_err};

#[derive(Default)]
pub struct EmbeddingQuery;

#[Object]
impl EmbeddingQuery {
    /// The embeddings API in use, or null when embedding happens on this server.
    /// Administrator only.
    async fn embedding_endpoint(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<EmbeddingEndpoint>> {
        access::require_admin(ctx)?;
        storage(ctx)?.embedding_endpoint().await.map_err(gql_err)
    }

    /// The local embedder's model. Administrator only.
    async fn local_embedding(&self, ctx: &Context<'_>) -> async_graphql::Result<LocalEmbedding> {
        access::require_admin(ctx)?;
        local_embedding(ctx).await
    }

    /// What a Hugging Face repository offers to embed with, without downloading
    /// anything. `revision` is a branch, tag or commit, `main` when null.
    /// Administrator only.
    async fn hugging_face_model(
        &self,
        ctx: &Context<'_>,
        repo: String,
        revision: Option<String>,
    ) -> async_graphql::Result<HubRepo> {
        access::require_admin(ctx)?;
        registry(ctx)?
            .model_store()
            .inspect(repo.trim(), revision.as_deref().unwrap_or_default())
            .await
            .map_err(gql_err)
    }
}

/// The local embedder's model.
#[derive(SimpleObject)]
pub struct LocalEmbedding {
    /// The model an administrator chose; null runs the embedder's built-in one.
    model: Option<LocalEmbeddingModel>,
    /// The built-in model, when an embedder plugin is loaded.
    builtin_model_id: Option<String>,
    builtin_dimensions: Option<u32>,
    /// Whether the loaded embedder plugin can run a model other than its own.
    custom_models_supported: bool,
    /// Where downloaded and hand-placed models live.
    models_directory: Option<String>,
    folders: Vec<ModelFolder>,
    /// The download in progress, or the last one since the server started.
    download: Option<ModelDownload>,
    /// The model being tested before search switches to it, or the last one
    /// since the server started.
    trial: Option<ModelTrial>,
}

async fn local_embedding(ctx: &Context<'_>) -> async_graphql::Result<LocalEmbedding> {
    let registry = registry(ctx)?;
    let store = registry.model_store();
    let builtin = registry.builtin_embedding();
    Ok(LocalEmbedding {
        model: registry.local_model(),
        builtin_model_id: builtin.as_ref().map(|claim| claim.model_id.clone()),
        builtin_dimensions: builtin.as_ref().map(|claim| claim.dimensions),
        custom_models_supported: builtin.as_ref().is_some_and(|claim| claim.custom_models),
        models_directory: store.dir().map(|dir| dir.display().to_string()),
        folders: store.folders().await.map_err(gql_err)?,
        download: store.download(),
        trial: registry.local_model_trial(),
    })
}

/// A model in the models directory to embed with.
#[derive(InputObject)]
pub struct LocalEmbeddingModelInput {
    /// A folder `localEmbedding.folders` lists.
    folder: String,
    /// One of the folder's `modelFiles`.
    model_file: String,
    #[graphql(default)]
    pooling: EmbeddingPooling,
    /// Must hold `{query}`.
    query_template: String,
    /// Must hold `{title}` or `{text}`.
    document_template: String,
    #[graphql(default = 256)]
    max_tokens: u32,
    /// Keep only this many leading dimensions; only for models trained to allow
    /// it (Matryoshka).
    truncate_dimensions: Option<u32>,
}

#[derive(InputObject)]
pub struct EmbeddingEndpointInput {
    /// The API's base, such as `https://api.openai.com/v1`.
    url: String,
    /// Null keeps the saved key while `url` is unchanged. Empty removes it.
    api_key: Option<String>,
    model: String,
    /// Ask the model to shorten its vectors. Most models can't.
    request_dimensions: Option<u32>,
    #[graphql(default)]
    query_prefix: String,
    #[graphql(default)]
    document_prefix: String,
}

#[derive(Default)]
pub struct EmbeddingMutation;

#[Object]
impl EmbeddingMutation {
    /// Use an embeddings API. Sends it a test first and saves nothing if that
    /// fails. From then on every title, overview, credit and search text goes to
    /// it, and changing anything but the key reindexes the library. Administrator
    /// only.
    async fn set_embedding_endpoint(
        &self,
        ctx: &Context<'_>,
        input: EmbeddingEndpointInput,
    ) -> async_graphql::Result<EmbeddingEndpoint> {
        access::require_admin(ctx)?;
        refuse_while_testing(registry(ctx)?)?;
        let storage = storage(ctx)?;
        let url = input.url.trim().to_string();
        let parsed = url::Url::parse(&url)
            .map_err(|_| async_graphql::Error::new("that isn't a valid URL"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(async_graphql::Error::new("the URL must use http or https"));
        }
        let model = input.model.trim().to_string();
        if model.is_empty() {
            return Err(async_graphql::Error::new("a model is required"));
        }
        let saved = storage.embedding_endpoint().await.map_err(gql_err)?;
        let endpoint = RemoteEmbedder::probe(EmbeddingEndpoint {
            api_key: resolve_key(input.api_key, saved.as_ref(), &url),
            url,
            model,
            dimensions: 0,
            request_dimensions: input.request_dimensions,
            query_prefix: input.query_prefix,
            document_prefix: input.document_prefix,
        })
        .await
        .map_err(gql_err)?;
        let embedder = RemoteEmbedder::new(endpoint.clone()).map_err(gql_err)?;
        storage
            .set_embedding_endpoint(Some(&endpoint))
            .await
            .map_err(gql_err)?;
        let registry = registry(ctx)?;
        registry.set_remote_embedder(Some(Arc::new(embedder)));
        // One source at a time: leaving the API later goes to the built-in model.
        storage
            .set_local_embedding_model(None)
            .await
            .map_err(gql_err)?;
        if registry.local_model().is_some() {
            registry.set_local_model(None).await.map_err(gql_err)?;
        }
        Ok(endpoint)
    }

    /// Go back to embedding on this server, which reindexes the library unless
    /// vectors from before the endpoint are still around. Administrator only.
    async fn clear_embedding_endpoint(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        access::require_admin(ctx)?;
        storage(ctx)?
            .set_embedding_endpoint(None)
            .await
            .map_err(gql_err)?;
        registry(ctx)?.set_remote_embedder(None);
        Ok(true)
    }

    /// Embed with a model from the models directory, on this server. Returns
    /// once the input checks out; the model is then run on a search and two
    /// titles, which can take a minute for a large model's first load, and
    /// saved only if it ranks them sensibly. `localEmbedding.trial` follows
    /// it. Once saved it replaces an embeddings API in use, and reindexes the
    /// library. Administrator only.
    async fn set_local_embedding_model(
        &self,
        ctx: &Context<'_>,
        input: LocalEmbeddingModelInput,
    ) -> async_graphql::Result<ModelTrial> {
        access::require_admin(ctx)?;
        let registry = registry(ctx)?;
        let folder = registry
            .model_store()
            .folder(input.folder.trim())
            .await
            .map_err(gql_err)?
            .ok_or_else(|| {
                async_graphql::Error::new("that folder isn't in the models directory")
            })?;
        let model = local_model(input, folder)?;
        registry.try_local_model(model).map_err(gql_err)
    }

    /// Embed with the local embedder's built-in model, dropping a chosen model
    /// and an embeddings API alike. Reindexes unless its vectors are still
    /// around. Administrator only.
    async fn use_builtin_embedding_model(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        access::require_admin(ctx)?;
        let registry = registry(ctx)?;
        let storage = storage(ctx)?;
        refuse_while_testing(registry)?;
        storage
            .set_embedding_endpoint(None)
            .await
            .map_err(gql_err)?;
        storage
            .set_local_embedding_model(None)
            .await
            .map_err(gql_err)?;
        registry.set_remote_embedder(None);
        registry.set_local_model(None).await.map_err(gql_err)?;
        Ok(true)
    }

    /// Download `modelFile` of a public Hugging Face repository, with its
    /// tokenizer and weights, into the models directory. Returns at once;
    /// `localEmbedding.download` follows it. `revision` is a branch, tag or
    /// commit, `main` when null. Administrator only.
    async fn download_embedding_model(
        &self,
        ctx: &Context<'_>,
        repo: String,
        revision: Option<String>,
        model_file: String,
    ) -> async_graphql::Result<ModelDownload> {
        access::require_admin(ctx)?;
        registry(ctx)?
            .model_store()
            .start_download(
                repo.trim(),
                revision.as_deref().unwrap_or_default(),
                model_file.trim(),
            )
            .await
            .map_err(gql_err)
    }

    /// Stop the download in progress, discarding what it fetched. False when
    /// none was running. Administrator only.
    async fn cancel_embedding_model_download(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<bool> {
        access::require_admin(ctx)?;
        Ok(registry(ctx)?.model_store().cancel_download().await)
    }

    /// Delete a folder from the models directory. Refused for the model in use.
    /// Administrator only.
    async fn delete_embedding_model_folder(
        &self,
        ctx: &Context<'_>,
        name: String,
    ) -> async_graphql::Result<bool> {
        access::require_admin(ctx)?;
        let registry = registry(ctx)?;
        if registry
            .local_model()
            .is_some_and(|model| model.folder == name)
        {
            return Err(async_graphql::Error::new(
                "search uses that model; choose another before deleting it",
            ));
        }
        registry
            .model_store()
            .delete(&name)
            .await
            .map_err(gql_err)?;
        Ok(true)
    }
}

/// Switching source while a model is being tried would race its save.
fn refuse_while_testing(registry: &PluginRegistry) -> async_graphql::Result<()> {
    match registry.local_model_trial() {
        Some(trial) if trial.phase == noflex_plugin_host::local_model::TrialPhase::Testing => Err(
            async_graphql::Error::new("a model is being tested; wait for it to finish"),
        ),
        _ => Ok(()),
    }
}

/// The model `input` describes, before it's measured, once it fits `folder`.
fn local_model(
    input: LocalEmbeddingModelInput,
    folder: ModelFolder,
) -> async_graphql::Result<LocalEmbeddingModel> {
    let bad = |message: &str| Err(async_graphql::Error::new(message.to_string()));
    let model_file = input.model_file.trim().to_string();
    if !folder.model_files.contains(&model_file) {
        return bad("that ONNX file isn't in the folder");
    }
    let Some(tokenizer_file) = folder.tokenizer_file else {
        return bad("the folder has no tokenizer.json");
    };
    if !input.query_template.contains("{query}") {
        return bad("the query template must include {query}");
    }
    if !input.document_template.contains("{title}") && !input.document_template.contains("{text}") {
        return bad("the document template must include {title} or {text}");
    }
    if !(MIN_TOKENS..=MAX_TOKENS).contains(&input.max_tokens) {
        return Err(async_graphql::Error::new(format!(
            "max tokens must be between {MIN_TOKENS} and {MAX_TOKENS}"
        )));
    }
    if input.truncate_dimensions == Some(0) {
        return bad("dimensions must be at least 1");
    }
    Ok(LocalEmbeddingModel {
        folder: folder.name,
        repo: folder.repo,
        revision: folder.revision,
        model_file,
        tokenizer_file,
        pooling: input.pooling,
        query_template: input.query_template,
        document_template: input.document_template,
        max_tokens: input.max_tokens,
        truncate_dimensions: input.truncate_dimensions,
        dimensions: 0,
    })
}

/// A saved key stays with the URL it was given for, so editing the URL can't hand
/// it to a different host.
fn resolve_key(
    given: Option<String>,
    saved: Option<&EmbeddingEndpoint>,
    url: &str,
) -> Option<String> {
    match given {
        Some(key) => Some(key.trim().to_string()).filter(|key| !key.is_empty()),
        None => saved
            .filter(|saved| saved.url == url)
            .and_then(|saved| saved.api_key.clone()),
    }
}

fn storage<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<dyn Storage>> {
    ctx.data::<Arc<dyn Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

fn registry<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<PluginRegistry>> {
    ctx.data::<Arc<PluginRegistry>>()
        .map_err(|_| async_graphql::Error::new("plugin host not configured"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> EmbeddingEndpoint {
        EmbeddingEndpoint {
            url: "https://a.example/v1".to_string(),
            api_key: Some("sk-saved".to_string()),
            model: "m".to_string(),
            dimensions: 3,
            request_dimensions: None,
            query_prefix: String::new(),
            document_prefix: String::new(),
        }
    }

    #[test]
    fn a_saved_key_never_follows_a_new_url() {
        let saved = saved();
        let same = "https://a.example/v1";
        let other = "https://b.example/v1";
        assert_eq!(
            resolve_key(None, Some(&saved), same).as_deref(),
            Some("sk-saved")
        );
        assert_eq!(resolve_key(None, Some(&saved), other), None);
        assert_eq!(
            resolve_key(Some("sk-new".into()), Some(&saved), other).as_deref(),
            Some("sk-new")
        );
        assert_eq!(resolve_key(Some("  ".into()), Some(&saved), same), None);
    }
}
