// SPDX-License-Identifier: AGPL-3.0-only
//
// The WIT side: reads the model spec once per instance, loads the tokenizer
// lazily on the first `embed` call into instance state, and caches it only on
// success: a call made before the files are in place fails with a
// plugin-error (never a trap), and a later call retries the load. The host
// re-instantiates the plugin when its config changes, so neither ever goes
// stale.

use std::sync::OnceLock;

use tokenizers::{Tokenizer, TruncationParams};

// The canonical `embedder-plugin` world plus WASI 0.3's random, which
// `__getrandom_v03_custom` draws from.
wit_bindgen::generate!({
    inline: r#"
        package noflex:embeddings;

        world embeddings {
            include noflex:plugin/embedder-plugin@0.1.0;
            import wasi:random/random@0.3.0;
        }
    "#,
    path: "../../crates/noflex-plugin-wit/wit",
    world: "noflex:embeddings/embeddings",
    generate_all,
});

/// Embedded plugin manifest. wit-bindgen + the wasm32-wasip3 linker
/// preserves `#[link_section]` items as custom sections in the final
/// component binary, so the host can read this without a post-build step.
#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use exports::noflex::plugin::{
    background,
    embedder::{self, EmbedInput},
};
use noflex::plugin::{host_assets, host_config, host_inference};

use crate::spec::ModelSpec;

/// The model, or why the config naming it is unusable.
static SPEC: OnceLock<Result<ModelSpec, String>> = OnceLock::new();
static TOKENIZER: OnceLock<Tokenizer> = OnceLock::new();

struct Embeddings;

/// The randomness behind tokenizers' getrandom 0.3, which predates WASI 0.3
/// and refuses to build for it; `.cargo/config.toml` selects its `custom`
/// backend, which calls this.
///
/// # Safety
///
/// `dest` must be valid for writes of `len` bytes, as getrandom guarantees.
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(
    dest: *mut u8,
    len: usize,
) -> Result<(), getrandom::Error> {
    let mut filled = 0;
    while filled < len {
        // A short read is allowed, but never an empty one.
        let bytes = wasi::random::random::get_random_bytes((len - filled) as u64);
        let n = bytes.len().min(len - filled);
        // SAFETY: `filled + n <= len`, within the caller's `dest`.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), dest.add(filled), n) };
        filled += n;
    }
    Ok(())
}

fn spec() -> Result<&'static ModelSpec, embedder::PluginError> {
    SPEC.get_or_init(|| ModelSpec::from_config(&host_config::read()))
        .as_ref()
        .map_err(|e| embedder::PluginError::BadInput(format!("embeddings: {e}")))
}

async fn ensure_tokenizer(spec: &ModelSpec) -> Result<(), embedder::PluginError> {
    if TOKENIZER.get().is_some() {
        return Ok(());
    }
    let bytes = host_assets::read_file(spec.tokenizer.clone())
        .await
        .map_err(|e| {
            embedder::PluginError::Internal(format!("embeddings: read tokenizer: {e:?}"))
        })?;
    let mut tokenizer = Tokenizer::from_bytes(&bytes)
        .map_err(|e| embedder::PluginError::Internal(format!("embeddings: load tokenizer: {e}")))?;
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length: spec.max_tokens,
            ..TruncationParams::default()
        }))
        .map_err(|e| embedder::PluginError::Internal(format!("embeddings: truncation: {e}")))?;
    // The host pads and masks. Many exported tokenizers pad every text to a
    // fixed length, and the host would take that padding for words: mean
    // pooling would average mostly padding into near-identical vectors.
    tokenizer.with_padding(None);
    // Concurrent embed calls may race the load; both copies are
    // identical, so losing the race is not an error.
    let _ = TOKENIZER.set(tokenizer);
    Ok(())
}

fn tokenize(
    spec: &ModelSpec,
    inputs: &[EmbedInput],
) -> Result<Vec<Vec<u32>>, embedder::PluginError> {
    let tokenizer = TOKENIZER.get().ok_or_else(|| {
        embedder::PluginError::Internal("embeddings: tokenizer missing after load".into())
    })?;
    inputs
        .iter()
        .map(|input| {
            tokenizer
                .encode(prompt(spec, input), true)
                .map(|encoding| encoding.get_ids().to_vec())
                .map_err(|e| embedder::PluginError::Internal(format!("embeddings: tokenize: {e}")))
        })
        .collect()
}

fn prompt(spec: &ModelSpec, input: &EmbedInput) -> String {
    match input {
        EmbedInput::Query(query) => spec.query_prompt(query),
        EmbedInput::Document(document) => spec.document_prompt(&document.title, &document.text),
    }
}

impl embedder::Guest for Embeddings {
    async fn embed(inputs: Vec<EmbedInput>) -> Result<Vec<Vec<f32>>, embedder::PluginError> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let spec = spec()?;
        ensure_tokenizer(spec).await?;
        let tokens = tokenize(spec, &inputs)?;
        host_inference::embed_tokens(spec.model.clone(), tokens)
            .await?
            .into_iter()
            .map(|vector| {
                spec.finish(vector)
                    .map_err(|e| embedder::PluginError::Internal(format!("embeddings: {e}")))
            })
            .collect()
    }
}

// -------- Background hook (stub — this plugin registers no [[tasks]]) --------

impl background::Guest for Embeddings {
    async fn run_task(
        task: String,
        cursor: Option<String>,
        payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        let _ = (cursor, payload);
        Err(background::PluginError::BadInput(format!(
            "embeddings: unknown background task `{task}`"
        )))
    }
}

export!(Embeddings);
