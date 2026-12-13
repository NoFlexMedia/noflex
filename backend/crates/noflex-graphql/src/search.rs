// SPDX-License-Identifier: AGPL-3.0-only
//
// Client-facing library search. Hybrid by default: lexical matches
// fused with embedding similarity (RRF) in the storage layer. With no
// embedder plugin loaded, hybrid silently degrades to lexical-only;
// an explicit `VECTOR` request instead errors so the client knows
// semantic search is unavailable. Reads are not auth-gated,
// consistent with the rest of the browse surface.

use std::sync::Arc;

use async_graphql::{Context, InputObject, Object, connection::Connection};
use noflex_core::{LibraryId, WorkKind};
use noflex_plugin_host::{EmbedInput, PluginRegistry, embed_inputs};
use noflex_storage::{
    HybridQuery, SearchFilters, SearchHit, SearchMode, Storage,
    search::{MATCHED_MEANING, is_usable_embedding},
};

use crate::error::gql_err;

/// Restrict media search results in addition to `kinds`.
#[derive(InputObject, Default)]
pub struct SearchFilterInput {
    /// Only works in this library that the caller can access.
    pub library_id: Option<LibraryId>,
    /// Exact release or publication year. Works with no year do not match.
    pub year: Option<i32>,
}

#[derive(Default)]
pub struct SearchQuery;

#[Object]
impl SearchQuery {
    /// Search every library by title, credited people and overview text
    /// and, when an embedder plugin is loaded, semantic similarity. Hits are
    /// score-ranked, best first; cursors are rank positions, so paging
    /// re-runs the search and reaches at most the top 100 hits. `first`
    /// defaults to 20, max 100. `kinds` omitted or empty searches all
    /// work kinds. All supplied filters must match.
    // Moving existing arguments into the input would break callers.
    #[allow(clippy::too_many_arguments)]
    #[graphql(complexity = "crate::paging::cost(first, 20, 100, child_complexity)")]
    async fn search(
        &self,
        ctx: &Context<'_>,
        text: String,
        #[graphql(default)] mode: SearchMode,
        kinds: Option<Vec<WorkKind>>,
        filters: Option<SearchFilterInput>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, SearchHit>> {
        let window = crate::paging::RankWindow::new(first, after, 20, 100, MAX_SEARCH_DEPTH)?;
        if window.first == 0 {
            return Ok(crate::paging::empty());
        }
        let storage = ctx
            .data::<Arc<dyn Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let request_user = crate::access::request_user(ctx)?;
        let access_user_id = request_user.access_user_id();
        let SearchFilterInput { library_id, year } = filters.unwrap_or_default();
        let filters = SearchFilters {
            kinds: kinds.unwrap_or_default(),
            library_id,
            year,
        };
        let limit = window.fetch().min(MAX_SEARCH_DEPTH) as u32;
        let hits = match mode {
            SearchMode::Lexical => storage
                .search_lexical(&text, &filters, access_user_id, limit)
                .await
                .map_err(gql_err),
            SearchMode::Vector => {
                let embedded = embed_query(ctx, &text)
                    .await?
                    .ok_or_else(|| async_graphql::Error::new("no embedder plugin is available"))?;
                let hits = storage
                    .search_vector(
                        &embedded.namespace,
                        &embedded.vector,
                        &filters,
                        access_user_id,
                        limit,
                    )
                    .await
                    .map_err(gql_err)?;
                Ok(hits
                    .into_iter()
                    .map(|hit| SearchHit {
                        work: hit.work,
                        access_checked: true,
                        exact_title: None,
                        score: hit.similarity,
                        similarity: Some(hit.similarity),
                        matched_fields: vec![MATCHED_MEANING.to_string()],
                    })
                    .collect())
            }
            SearchMode::Hybrid => {
                // Best-effort embed: a missing registry, an unloaded
                // embedder, or a failing plugin call all degrade to
                // vectorless hybrid, which the storage layer treats
                // as lexical-only.
                let embedded = match embed_query(ctx, &text).await {
                    Ok(embedded) => embedded,
                    Err(e) => {
                        tracing::warn!(error = %e.message, "embedder failed; hybrid search degrading to lexical-only");
                        None
                    }
                };
                let (vector_namespace, query_vector) = match embedded {
                    Some(e) => (e.namespace, Some(e.vector)),
                    None => (String::new(), None),
                };
                storage
                    .search_hybrid(&HybridQuery {
                        access_user_id,
                        text,
                        query_vector,
                        vector_namespace,
                        filters,
                        limit,
                        mode: SearchMode::Hybrid,
                    })
                    .await
                    .map_err(gql_err)
            }
        }?;
        Ok(window.connection(
            hits.into_iter()
                .map(|mut hit| {
                    hit.access_checked = true;
                    hit
                })
                .collect(),
        ))
    }
}

/// Deepest rank a search page reaches; storage is never asked for more.
const MAX_SEARCH_DEPTH: usize = 100;

struct EmbeddedQuery {
    namespace: String,
    vector: Vec<f32>,
}

/// Embed one query text with the highest-priority embedder plugin.
/// `Ok(None)` covers both "no registry in the schema context" and
/// "no embedder loaded"; `Err` is a failing plugin call or a vector no work
/// could be ranked against.
async fn embed_query(
    ctx: &Context<'_>,
    text: &str,
) -> async_graphql::Result<Option<EmbeddedQuery>> {
    let Ok(registry) = ctx.data::<Arc<PluginRegistry>>() else {
        return Ok(None);
    };
    let outcome = embed_inputs(registry, vec![EmbedInput::Query(text.to_string())])
        .await
        .map_err(gql_err)?;
    let Some(embedded) = outcome.and_then(|o| {
        o.vectors.into_iter().next().map(|vector| EmbeddedQuery {
            namespace: o.namespace,
            vector,
        })
    }) else {
        return Ok(None);
    };
    if !is_usable_embedding(&embedded.vector) {
        return Err(async_graphql::Error::new(
            "the embedder returned an unusable vector",
        ));
    }
    Ok(Some(embedded))
}
