// SPDX-License-Identifier: AGPL-3.0-only
//
// Text embedding graphs: token sequences in, one vector per sequence out,
// pooled the way the model was trained to be.

use noflex_storage::domain::EmbeddingPooling;
use ort::{
    session::{RunOptions, Session},
    value::TensorRef,
};

use crate::InferenceError;

/// What an embedding graph calls its pooled vector: sentence-transformers'
/// exports, then a CLIP-style tower's projection into the space it shares
/// with another tower (CLAP's text tower gives only that), then its pooler.
const SENTENCE_OUTPUTS: [&str; 3] = ["sentence_embedding", "text_embeds", "pooler_output"];

// Keep the full 64-input search batch at the administrator's 2048-token limit.
const MAX_ROWS: usize = 64;
const MAX_COLUMNS: usize = 2048;
const MAX_PADDED_TOKENS: usize = 128 * 1024;

/// What a loaded graph takes and gives, beyond `input_ids`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Graph {
    /// Takes `token_type_ids`, as BERT-family graphs do: all zeros for one text.
    token_type_ids: bool,
    /// Takes an `attention_mask`. SigLIP's text tower takes none: its
    /// sequences are padded to a fixed length by the tokenizer, and it pools
    /// the last token.
    attention_mask: bool,
    /// Gives a vector already pooled, under this name (`SENTENCE_OUTPUTS`).
    sentence_embedding: Option<String>,
    /// Gives each token's vector under this name: `last_hidden_state`, or else
    /// the only output of rank 3.
    token_output: Option<String>,
}

/// How to read one vector per sequence out of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Readout {
    SentenceEmbedding(String),
    Mean(String),
    Cls(String),
}

impl Graph {
    pub(crate) fn of(session: &Session) -> Self {
        let outputs = session.outputs();
        let token_output = outputs
            .iter()
            .find(|output| output.name() == "last_hidden_state")
            .or_else(|| {
                let mut rank3 = outputs
                    .iter()
                    .filter(|output| output.dtype().tensor_shape().is_some_and(|s| s.len() == 3));
                rank3.next().filter(|_| rank3.next().is_none())
            })
            .map(|output| output.name().to_string());
        Self {
            token_type_ids: session
                .inputs()
                .iter()
                .any(|input| input.name() == "token_type_ids"),
            attention_mask: session
                .inputs()
                .iter()
                .any(|input| input.name() == "attention_mask"),
            sentence_embedding: SENTENCE_OUTPUTS
                .iter()
                .find(|name| outputs.iter().any(|output| output.name() == **name))
                .map(|name| (*name).to_string()),
            token_output,
        }
    }

    pub(crate) fn readout(&self, pooling: EmbeddingPooling) -> Result<Readout, InferenceError> {
        let tokens = || {
            self.token_output.clone().ok_or_else(|| {
                InferenceError::Load(
                    "the model has no per-token output (`last_hidden_state`) to pool".to_string(),
                )
            })
        };
        match pooling {
            EmbeddingPooling::Auto => match &self.sentence_embedding {
                Some(name) => Ok(Readout::SentenceEmbedding(name.clone())),
                None => tokens().map(Readout::Mean),
            },
            EmbeddingPooling::Mean => tokens().map(Readout::Mean),
            EmbeddingPooling::Cls => tokens().map(Readout::Cls),
        }
    }
}

/// Token sequences padded into the rectangle a graph takes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Batch {
    rows: usize,
    columns: usize,
    ids: Vec<i64>,
    mask: Vec<i64>,
}

impl Batch {
    /// Reject oversized requests before admission or graph loading.
    pub(crate) fn validate(tokens: &[Vec<u32>]) -> Result<(), InferenceError> {
        if tokens.len() > MAX_ROWS {
            return Err(InferenceError::InvalidTensors(
                "too many embedding sequences",
            ));
        }
        Self::padded_len(tokens.len(), Self::longest(tokens)).map(|_| ())
    }

    fn longest(tokens: &[Vec<u32>]) -> usize {
        tokens.iter().map(Vec::len).max().unwrap_or(0)
    }

    fn padded_len(rows: usize, columns: usize) -> Result<usize, InferenceError> {
        rows.checked_mul(columns)
            .filter(|&cells| {
                rows <= MAX_ROWS
                    && columns <= MAX_COLUMNS
                    && (1..=MAX_PADDED_TOKENS).contains(&cells)
            })
            .ok_or(InferenceError::InvalidTensors(
                "invalid embedding batch size or token budget exceeded",
            ))
    }

    /// Pads to `length`, cutting anything longer, or else to the longest sequence.
    pub(crate) fn new(tokens: &[Vec<u32>], length: Option<usize>) -> Result<Self, InferenceError> {
        let columns = length.unwrap_or_else(|| Self::longest(tokens));
        let cells = Self::padded_len(tokens.len(), columns)?;
        let mut ids = vec![0; cells];
        let mut mask = vec![0; cells];
        for (row, sequence) in tokens.iter().enumerate() {
            for (column, token) in sequence.iter().take(columns).enumerate() {
                ids[row * columns + column] = i64::from(*token);
                mask[row * columns + column] = 1;
            }
        }
        Ok(Self {
            rows: tokens.len(),
            columns,
            ids,
            mask,
        })
    }
}

pub(crate) fn run(
    session: &mut Session,
    graph: &Graph,
    readout: &Readout,
    batch: &Batch,
    options: &RunOptions,
) -> Result<Vec<Vec<f32>>, InferenceError> {
    let failed = |e: ort::Error| InferenceError::Run(e.to_string());
    let shape = [batch.rows, batch.columns];
    let types = graph.token_type_ids.then(|| vec![0i64; batch.ids.len()]);
    let mut inputs = ort::inputs![
        "input_ids" => TensorRef::from_array_view((shape, batch.ids.as_slice())).map_err(failed)?,
    ];
    if graph.attention_mask {
        inputs.push((
            "attention_mask".into(),
            TensorRef::from_array_view((shape, batch.mask.as_slice()))
                .map_err(failed)?
                .into(),
        ));
    }
    if let Some(types) = &types {
        inputs.push((
            "token_type_ids".into(),
            TensorRef::from_array_view((shape, types.as_slice()))
                .map_err(failed)?
                .into(),
        ));
    }
    let outputs = session.run_with_options(inputs, options).map_err(failed)?;
    let name = match readout {
        Readout::SentenceEmbedding(name) | Readout::Mean(name) | Readout::Cls(name) => name,
    };
    let output = outputs
        .get(name)
        .ok_or_else(|| InferenceError::Run(format!("the model has no `{name}` output")))?;
    let (output_shape, values) = output.try_extract_tensor::<f32>().map_err(failed)?;
    if batch.rows == 0 || values.len() % batch.rows != 0 {
        return Err(InferenceError::Run(format!(
            "{} values don't divide among {} sequences",
            values.len(),
            batch.rows
        )));
    }
    match readout {
        Readout::SentenceEmbedding(_) => Ok(values
            .chunks_exact(values.len() / batch.rows)
            .map(<[f32]>::to_vec)
            .collect()),
        Readout::Mean(_) | Readout::Cls(_) => {
            let [rows, columns, width] = output_shape[..] else {
                return Err(InferenceError::Run(format!(
                    "`{name}` has shape {output_shape:?}, not (batch, tokens, dimensions)"
                )));
            };
            if usize::try_from(rows).ok() != Some(batch.rows)
                || usize::try_from(columns).ok() != Some(batch.columns)
            {
                return Err(InferenceError::Run(format!(
                    "`{name}` has shape {output_shape:?} for {} sequences of {}",
                    batch.rows, batch.columns
                )));
            }
            let width = usize::try_from(width)
                .ok()
                .filter(|width| *width > 0 && batch.columns > 0)
                .ok_or_else(|| InferenceError::Run(format!("`{name}` is empty")))?;
            Ok(pool(
                values,
                &batch.mask,
                batch.columns,
                width,
                matches!(readout, Readout::Cls(_)),
            ))
        }
    }
}

/// One vector per row of `values`, a (rows, columns, width) tensor: its first
/// token's, or the mean of the tokens `mask` keeps.
fn pool(values: &[f32], mask: &[i64], columns: usize, width: usize, first: bool) -> Vec<Vec<f32>> {
    values
        .chunks_exact(columns * width)
        .zip(mask.chunks_exact(columns))
        .map(|(row, mask)| {
            if first {
                return row[..width].to_vec();
            }
            let mut sum = vec![0.0f32; width];
            let mut kept = 0usize;
            for (token, _) in row
                .chunks_exact(width)
                .zip(mask)
                .filter(|(_, keep)| **keep != 0)
            {
                sum.iter_mut().zip(token).for_each(|(s, v)| *s += v);
                kept += 1;
            }
            if kept > 0 {
                sum.iter_mut().for_each(|s| *s /= kept as f32);
            }
            sum
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batches_pad_to_the_longest_and_mask_the_padding() {
        let batch = Batch::new(&[vec![5, 6, 7], vec![8]], None).unwrap();
        assert_eq!((batch.rows, batch.columns), (2, 3));
        assert_eq!(batch.ids, [5, 6, 7, 8, 0, 0]);
        assert_eq!(batch.mask, [1, 1, 1, 1, 0, 0]);
    }

    #[test]
    fn static_batches_pad_or_cut_to_the_fixed_length() {
        let batch = Batch::new(&[vec![5, 6, 7]], Some(2)).unwrap();
        assert_eq!((batch.ids, batch.mask), (vec![5, 6], vec![1, 1]));
        let batch = Batch::new(&[vec![5]], Some(3)).unwrap();
        assert_eq!((batch.ids, batch.mask), (vec![5, 0, 0], vec![1, 0, 0]));
    }

    #[test]
    fn embedding_budget_counts_padded_cells_not_just_supplied_tokens() {
        let mut rows = vec![vec![7]; MAX_ROWS];
        rows[0].resize(MAX_COLUMNS, 9);
        let batch = Batch::new(&rows, None).unwrap();
        assert_eq!(batch.ids.len(), MAX_PADDED_TOKENS);
        assert_eq!(batch.mask.len(), MAX_PADDED_TOKENS);
        rows.push(vec![8]);
        assert!(rows.iter().map(Vec::len).sum::<usize>() < MAX_PADDED_TOKENS);
        assert!(matches!(
            Batch::new(&rows, None),
            Err(InferenceError::InvalidTensors(_))
        ));
        assert!(Batch::new(&[vec![1]], Some(usize::MAX)).is_err());
    }

    #[test]
    fn pooling_averages_kept_tokens_or_takes_the_first() {
        // Two rows of three tokens, width 2; the second row's last token is padding.
        let values = [
            1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 10.0, 20.0, 30.0, 40.0, 99.0, 99.0,
        ];
        let mask = [1, 1, 1, 1, 1, 0];
        assert_eq!(
            pool(&values, &mask, 3, 2, false),
            vec![vec![3.0, 4.0], vec![20.0, 30.0]]
        );
        assert_eq!(
            pool(&values, &mask, 3, 2, true),
            vec![vec![1.0, 2.0], vec![10.0, 20.0]]
        );
    }

    #[test]
    fn readout_prefers_the_graphs_own_pooling_only_on_auto() {
        let both = Graph {
            token_type_ids: false,
            attention_mask: true,
            sentence_embedding: Some("sentence_embedding".to_string()),
            token_output: Some("last_hidden_state".to_string()),
        };
        assert_eq!(
            both.readout(EmbeddingPooling::Auto).unwrap(),
            Readout::SentenceEmbedding("sentence_embedding".to_string())
        );
        assert_eq!(
            both.readout(EmbeddingPooling::Cls).unwrap(),
            Readout::Cls("last_hidden_state".to_string())
        );
        let tokens_only = Graph {
            sentence_embedding: None,
            ..both.clone()
        };
        assert_eq!(
            tokens_only.readout(EmbeddingPooling::Auto).unwrap(),
            Readout::Mean("last_hidden_state".to_string())
        );
        let pooled_only = Graph {
            token_output: None,
            ..both
        };
        assert!(pooled_only.readout(EmbeddingPooling::Mean).is_err());
    }
}
