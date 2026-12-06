// SPDX-License-Identifier: AGPL-3.0-only
//
// Photo search's query side — first-party WASM plugin.
//
// SigLIP 2 places pictures and text in one space. Photos' analysis worker runs
// the image tower in the host over every photo; this plugin owns the text
// tower's tokenizer and the model's conventions (lowercased text, padded to
// its 64 tokens), and the graph runs natively in the host through
// `host-inference`. Its `[embedding] purpose = "photos"` keeps it out of the
// works index, which has its own embedder.
//
// The tokenizer loads lazily on the first `embed` call and is cached only on
// success, as in `noflex-embeddings-local`.

#![cfg(target_arch = "wasm32")]

use std::sync::OnceLock;

use tokenizers::{PaddingParams, PaddingStrategy, Tokenizer, TruncationParams};

wit_bindgen::generate!({
    inline: r#"
        package noflex:siglip;

        world siglip {
            include noflex:plugin/embedder-plugin@0.5.0;
            import wasi:random/random@0.3.0;
        }
    "#,
    path: "../../crates/noflex-plugin-wit/wit",
    world: "noflex:siglip/siglip",
    generate_all,
});

#[unsafe(link_section = "noflex:manifest")]
#[used]
static NOFLEX_MANIFEST: [u8; include_bytes!("manifest.toml").len()] =
    *include_bytes!("manifest.toml");

use exports::noflex::plugin::{
    background,
    embedder::{self, EmbedInput},
};
use noflex::plugin::{host_assets, host_inference};

const TOKENIZER_ASSET: &str = "siglip2-base-p16-224/tokenizer.json";
const MODEL_ASSET: &str = "siglip2-base-p16-224/text_model_quantized.onnx";

/// The text tower's fixed length. It reads no attention mask, so every
/// sequence is padded to exactly this, as in training.
const TOKENS: usize = 64;

/// The manifest's `[embedding] dimensions`.
const DIMENSIONS: usize = 768;

static TOKENIZER: OnceLock<Tokenizer> = OnceLock::new();

struct Siglip;

/// See `noflex-embeddings-local`: getrandom 0.3 predates WASI 0.3.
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
        let bytes = wasi::random::random::get_random_bytes((len - filled) as u64);
        let n = bytes.len().min(len - filled);
        // SAFETY: `filled + n <= len`, within the caller's `dest`.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), dest.add(filled), n) };
        filled += n;
    }
    Ok(())
}

async fn ensure_tokenizer() -> Result<(), embedder::PluginError> {
    if TOKENIZER.get().is_some() {
        return Ok(());
    }
    let bytes = host_assets::read_file(TOKENIZER_ASSET.to_string())
        .await
        .map_err(|e| embedder::PluginError::Internal(format!("siglip: read tokenizer: {e:?}")))?;
    let mut tokenizer = Tokenizer::from_bytes(&bytes)
        .map_err(|e| embedder::PluginError::Internal(format!("siglip: load tokenizer: {e}")))?;
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length: TOKENS,
            ..TruncationParams::default()
        }))
        .map_err(|e| embedder::PluginError::Internal(format!("siglip: truncation: {e}")))?;
    // The file pads to 64 with `<pad>` already; this keeps it so whatever
    // the file says.
    let padding = PaddingParams {
        strategy: PaddingStrategy::Fixed(TOKENS),
        ..tokenizer.get_padding().cloned().unwrap_or_default()
    };
    tokenizer.with_padding(Some(padding));
    let _ = TOKENIZER.set(tokenizer);
    Ok(())
}

/// SigLIP 2 was trained on lowercased text. Documents never come here: the
/// pictures are the documents, and the host embeds those.
fn text(input: &EmbedInput) -> String {
    match input {
        EmbedInput::Query(query) => query.to_lowercase(),
        EmbedInput::Document(document) => {
            format!("{} {}", document.title, document.text).to_lowercase()
        }
    }
}

fn tokenize(inputs: &[EmbedInput]) -> Result<Vec<Vec<u32>>, embedder::PluginError> {
    let tokenizer = TOKENIZER.get().ok_or_else(|| {
        embedder::PluginError::Internal("siglip: tokenizer missing after load".into())
    })?;
    inputs
        .iter()
        .map(|input| {
            tokenizer
                .encode(text(input), true)
                .map(|encoding| encoding.get_ids().to_vec())
                .map_err(|e| embedder::PluginError::Internal(format!("siglip: tokenize: {e}")))
        })
        .collect()
}

fn normalized(mut vector: Vec<f32>) -> Result<Vec<f32>, embedder::PluginError> {
    if vector.len() != DIMENSIONS {
        return Err(embedder::PluginError::Internal(format!(
            "siglip: model output {} dimensions, want {DIMENSIONS}",
            vector.len()
        )));
    }
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        vector.iter_mut().for_each(|v| *v /= norm);
    }
    Ok(vector)
}

impl embedder::Guest for Siglip {
    async fn embed(inputs: Vec<EmbedInput>) -> Result<Vec<Vec<f32>>, embedder::PluginError> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        ensure_tokenizer().await?;
        let tokens = tokenize(&inputs)?;
        host_inference::embed_tokens(MODEL_ASSET.to_string(), tokens)
            .await?
            .into_iter()
            .map(normalized)
            .collect()
    }
}

impl background::Guest for Siglip {
    async fn run_task(
        task: String,
        cursor: Option<String>,
        payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        let _ = (cursor, payload);
        Err(background::PluginError::BadInput(format!(
            "siglip: unknown background task `{task}`"
        )))
    }
}

export!(Siglip);
