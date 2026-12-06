// SPDX-License-Identifier: AGPL-3.0-only
//
// The model this instance embeds with: the built-in EmbeddingGemma 2, or the
// one the host hands over as `[embedding_model]` in the plugin's config when an
// administrator chose their own (docs/PLUGINS.md, "Embedder plugins").

use serde::Deserialize;

/// Everything about a model the guest needs to know to talk to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSpec {
    /// Asset name of the ONNX graph, passed to `host-inference`.
    pub model: String,
    /// Asset name of the Hugging Face `tokenizer.json`.
    pub tokenizer: String,
    /// `{query}` becomes the search text.
    pub query_template: String,
    /// `{title}` and `{text}` become the work's.
    pub document_template: String,
    /// Longest token sequence embedded.
    pub max_tokens: usize,
    /// Keep only this many leading dimensions; `None` keeps them all.
    pub dimensions: Option<usize>,
}

/// The shortest and longest sequence an administrator may ask for. Inference
/// time grows with length, and the host caps document text well under the top.
pub const MIN_TOKENS: usize = 16;
pub const MAX_TOKENS: usize = 2048;

/// The `[embedding_model]` table, as the host writes it.
#[derive(Debug, Deserialize)]
struct Configured {
    model: String,
    tokenizer: String,
    query_template: String,
    document_template: String,
    max_tokens: usize,
    dimensions: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
struct Config {
    embedding_model: Option<Configured>,
}

impl ModelSpec {
    /// EmbeddingGemma 2, from the release bundle's assets.
    ///
    /// Its prompts are the task prompts it was trained with and retrieves worse
    /// without. It outputs 768 dimensions and is trained so a prefix stands
    /// alone; on BEIR SciFact, nDCG@10 is 0.841 at 768, 0.842 at 512 and 0.828
    /// at 256, and a vector at 512 costs a third less to store and compare. 256
    /// tokens is well past what the host sends for a work.
    pub fn builtin() -> Self {
        Self {
            model: "embeddinggemma-2/model_text.onnx".to_string(),
            tokenizer: "embeddinggemma-2/tokenizer.json".to_string(),
            query_template: "task: search result | query: {query}".to_string(),
            document_template: "title: {title} | text: {text}".to_string(),
            max_tokens: 256,
            dimensions: Some(512),
        }
    }

    /// The model `config` (the TOML `host-config.read` returns) names, or the
    /// built-in one when it names none.
    ///
    /// # Errors
    /// A message for the administrator when the table is there but unusable.
    pub fn from_config(config: &str) -> Result<Self, String> {
        let config: Config = toml::from_str(config).map_err(|e| format!("config: {e}"))?;
        let Some(model) = config.embedding_model else {
            return Ok(Self::builtin());
        };
        if !(MIN_TOKENS..=MAX_TOKENS).contains(&model.max_tokens) {
            return Err(format!(
                "max_tokens must be between {MIN_TOKENS} and {MAX_TOKENS}"
            ));
        }
        if model.dimensions == Some(0) {
            return Err("dimensions must be at least 1".to_string());
        }
        Ok(Self {
            model: model.model,
            tokenizer: model.tokenizer,
            query_template: model.query_template,
            document_template: model.document_template,
            max_tokens: model.max_tokens,
            dimensions: model.dimensions,
        })
    }

    pub fn query_prompt(&self, query: &str) -> String {
        fill(&self.query_template, &[("query", query)])
    }

    pub fn document_prompt(&self, title: &str, text: &str) -> String {
        fill(&self.document_template, &[("title", title), ("text", text)])
    }

    /// `vector` cut to the claimed dimensionality, back at unit length: a
    /// shortened vector is only comparable once it is, and not every model
    /// normalizes its own output.
    ///
    /// # Errors
    /// When the model outputs fewer dimensions than claimed.
    pub fn finish(&self, mut vector: Vec<f32>) -> Result<Vec<f32>, String> {
        if let Some(dimensions) = self.dimensions {
            if vector.len() < dimensions {
                return Err(format!(
                    "model output {} dimensions, want at least {dimensions}",
                    vector.len()
                ));
            }
            vector.truncate(dimensions);
        }
        let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 0.0 {
            vector.iter_mut().for_each(|v| *v /= norm);
        }
        Ok(vector)
    }
}

/// `template` with each `{name}` replaced in one pass, so a title holding
/// `{text}` stays as written.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    'scan: while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        for (name, value) in values {
            if let Some(tail) = after
                .strip_prefix(name)
                .and_then(|tail| tail.strip_prefix('}'))
            {
                out.push_str(value);
                rest = tail;
                continue 'scan;
            }
        }
        out.push('{');
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUSTOM: &str = r#"
        unrelated = "kept by other settings"

        [embedding_model]
        model = "models/bge/onnx/model.onnx"
        tokenizer = "models/bge/tokenizer.json"
        pooling = "cls"
        query_template = "Represent this sentence for searching relevant passages: {query}"
        document_template = "{title}. {text}"
        max_tokens = 512
    "#;

    #[test]
    fn no_table_is_the_builtin_model() {
        assert_eq!(ModelSpec::from_config("").unwrap(), ModelSpec::builtin());
        assert_eq!(
            ModelSpec::from_config("other = 1").unwrap(),
            ModelSpec::builtin()
        );
    }

    #[test]
    fn reads_the_hosts_table() {
        let spec = ModelSpec::from_config(CUSTOM).unwrap();
        assert_eq!(spec.model, "models/bge/onnx/model.onnx");
        assert_eq!(spec.tokenizer, "models/bge/tokenizer.json");
        assert_eq!(spec.max_tokens, 512);
        assert_eq!(spec.dimensions, None);
        assert_eq!(spec.document_prompt("Jaws", "A shark."), "Jaws. A shark.");
    }

    #[test]
    fn refuses_unusable_values() {
        let bad = CUSTOM.replace("max_tokens = 512", "max_tokens = 4");
        assert!(ModelSpec::from_config(&bad).is_err());
        let zero = format!("{CUSTOM}\ndimensions = 0");
        assert!(ModelSpec::from_config(&zero).is_err());
    }

    #[test]
    fn builtin_prompts_are_the_trained_ones() {
        let spec = ModelSpec::builtin();
        assert_eq!(
            spec.query_prompt("sharks"),
            "task: search result | query: sharks"
        );
        assert_eq!(
            spec.document_prompt("Jaws", "A shark."),
            "title: Jaws | text: A shark."
        );
    }

    #[test]
    fn fill_replaces_once_and_leaves_strangers() {
        assert_eq!(
            fill(
                "{title}: {text} {other} {",
                &[("title", "{text}"), ("text", "b")]
            ),
            "{text}: b {other} {"
        );
    }

    #[test]
    fn finish_truncates_and_normalizes() {
        let spec = ModelSpec::builtin();
        let out = spec.finish(vec![3.0; 768]).unwrap();
        assert_eq!(out.len(), 512);
        let norm: f32 = out.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5);
        assert!(spec.finish(vec![1.0; 100]).is_err());

        let whole = ModelSpec {
            dimensions: None,
            ..spec
        };
        assert_eq!(whole.finish(vec![0.0, 2.0]).unwrap(), vec![0.0, 1.0]);
    }
}
