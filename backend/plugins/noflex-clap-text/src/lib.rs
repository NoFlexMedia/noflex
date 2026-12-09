// SPDX-License-Identifier: AGPL-3.0-only
//
// Music search's query side, and the words music is tagged with — first-party
// WASM plugin.
//
// CLAP places sound and text in one space. Music's sonic analysis runs the
// audio tower in the host over every track; this plugin owns the text tower's
// tokenizer and the model's conventions, and the graph runs natively in the
// host through `host-inference`. Its `[embedding] purpose = "music"` keeps it
// out of the works index and Photos, which have their own embedders.
//
// The tokenizer loads lazily on the first `embed` call and is cached only on
// success, as in `noflex-embeddings-local`.

#![cfg(target_arch = "wasm32")]

use std::sync::OnceLock;

use tokenizers::{Tokenizer, TruncationParams};

wit_bindgen::generate!({
    inline: r#"
        package noflex:clap-text;

        world clap-text {
            include noflex:plugin/embedder-plugin@0.1.0;
            import wasi:random/random@0.3.0;
        }
    "#,
    path: "../../crates/noflex-plugin-wit/wit",
    world: "noflex:clap-text/clap-text",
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

const TOKENIZER_ASSET: &str = "clap-music-speech/tokenizer.json";
const MODEL_ASSET: &str = "clap-music-speech/text_model.onnx";

/// CLAP was trained on captions of at most 77 tokens, `<s>` and `</s>`
/// included.
const TOKENS: usize = 77;

/// The manifest's `[embedding] dimensions`.
const DIMENSIONS: usize = 512;

static TOKENIZER: OnceLock<Tokenizer> = OnceLock::new();

struct ClapText;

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
        .map_err(|e| {
            embedder::PluginError::Internal(format!("clap-text: read tokenizer: {e:?}"))
        })?;
    let mut tokenizer = Tokenizer::from_bytes(&bytes)
        .map_err(|e| embedder::PluginError::Internal(format!("clap-text: load tokenizer: {e}")))?;
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length: TOKENS,
            ..TruncationParams::default()
        }))
        .map_err(|e| embedder::PluginError::Internal(format!("clap-text: truncation: {e}")))?;
    // Each text runs alone: the tower reads no attention mask, so padding
    // would be read as words.
    tokenizer.with_padding(None);
    let _ = TOKENIZER.set(tokenizer);
    Ok(())
}

/// Documents never come here: the tracks are the documents, and the host
/// embeds their sound.
fn text(input: &EmbedInput) -> String {
    match input {
        EmbedInput::Query(query) => query.clone(),
        EmbedInput::Document(document) => format!("{} {}", document.title, document.text),
    }
}

fn tokenize(input: &EmbedInput) -> Result<Vec<u32>, embedder::PluginError> {
    let tokenizer = TOKENIZER.get().ok_or_else(|| {
        embedder::PluginError::Internal("clap-text: tokenizer missing after load".into())
    })?;
    tokenizer
        .encode(text(input), true)
        .map(|encoding| encoding.get_ids().to_vec())
        .map_err(|e| embedder::PluginError::Internal(format!("clap-text: tokenize: {e}")))
}

fn normalized(mut vector: Vec<f32>) -> Result<Vec<f32>, embedder::PluginError> {
    if vector.len() != DIMENSIONS {
        return Err(embedder::PluginError::Internal(format!(
            "clap-text: model output {} dimensions, want {DIMENSIONS}",
            vector.len()
        )));
    }
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        vector.iter_mut().for_each(|v| *v /= norm);
    }
    Ok(vector)
}

impl embedder::Guest for ClapText {
    async fn embed(inputs: Vec<EmbedInput>) -> Result<Vec<Vec<f32>>, embedder::PluginError> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        ensure_tokenizer().await?;
        let mut vectors = Vec::with_capacity(inputs.len());
        for input in &inputs {
            let tokens = tokenize(input)?;
            let mut embedded =
                host_inference::embed_tokens(MODEL_ASSET.to_string(), vec![tokens]).await?;
            if embedded.len() != 1 {
                return Err(embedder::PluginError::Internal(format!(
                    "clap-text: {} vectors for one text",
                    embedded.len()
                )));
            }
            vectors.push(normalized(embedded.remove(0))?);
        }
        Ok(vectors)
    }
}

impl background::Guest for ClapText {
    async fn run_task(
        task: String,
        cursor: Option<String>,
        payload: Option<String>,
    ) -> Result<background::TaskOutcome, background::PluginError> {
        let _ = (cursor, payload);
        Err(background::PluginError::BadInput(format!(
            "clap-text: unknown background task `{task}`"
        )))
    }
}

export!(ClapText);
