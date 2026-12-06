// SPDX-License-Identifier: AGPL-3.0-only

//! What Photos' models see. Each module prepares a picture the way its
//! model was trained to take it and reads the model's answer back into
//! boxes, vectors and text; [`Runner`] runs the graphs themselves, so
//! nothing here loads a model or knows where it runs.
//!
//! Pictures come in upright, as `image::RgbImage`, and every box and point
//! that comes back is a fraction of the picture's sides.

use std::{collections::HashMap, path::Path};

use async_trait::async_trait;
pub use noflex_core::tensor::{Tensor, TensorData};

pub mod cluster;
pub mod duplicates;
pub mod faces;
pub mod labels;
pub mod objects;
pub mod ocr;
pub mod pets;
pub mod phash;
pub mod preprocess;
pub mod siglip;

/// Runs an ONNX graph on named inputs, giving back every output by name.
#[async_trait]
pub trait Runner: Send + Sync {
    async fn run(
        &self,
        model: &Path,
        inputs: Vec<(String, Tensor)>,
    ) -> Result<HashMap<String, Tensor>, VisionError>;
}

/// Why a picture couldn't be read.
#[derive(Debug, Clone, thiserror::Error)]
pub enum VisionError {
    /// The model couldn't run; a later call may succeed.
    #[error("model: {0}")]
    Model(String),
    /// The model ran but answered in a shape this code doesn't expect, which
    /// means the wrong file is pinned.
    #[error("unexpected model output: {0}")]
    Output(String),
}

/// The output `name` as floats, or an [`VisionError::Output`] naming it.
pub(crate) fn output<'a>(
    outputs: &'a HashMap<String, Tensor>,
    name: &str,
) -> Result<&'a Tensor, VisionError> {
    outputs
        .get(name)
        .filter(|tensor| tensor.as_f32().is_some())
        .ok_or_else(|| VisionError::Output(format!("no `{name}`")))
}

/// Scales `vector` to unit length, so a dot product is its cosine.
pub fn normalize(mut vector: Vec<f32>) -> Vec<f32> {
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        vector.iter_mut().for_each(|v| *v /= norm);
    }
    vector
}

/// The cosine of two unit vectors.
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    // Eight running sums the compiler can keep in one vector register; a
    // single one is summed in order, a value at a time, several times
    // slower. Clustering and duplicates spend their time here.
    let len = a.len().min(b.len());
    let (a, a_tail) = a[..len].as_chunks::<8>();
    let (b, b_tail) = b[..len].as_chunks::<8>();
    let mut lanes = [0.0f32; 8];
    for (x, y) in a.iter().zip(b) {
        for lane in 0..8 {
            lanes[lane] += x[lane] * y[lane];
        }
    }
    lanes.iter().sum::<f32>() + a_tail.iter().zip(b_tail).map(|(x, y)| x * y).sum::<f32>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_sums_every_pair_whatever_the_length() {
        let a: Vec<f32> = (1..=13).map(|v| v as f32).collect();
        let b: Vec<f32> = (1..=13).map(|v| 0.5 * v as f32).collect();
        let naive: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
        assert_eq!(dot(&a, &b), naive);
        assert_eq!(dot(&a[..10], &b), dot(&a[..10], &b[..10]));
    }
}
