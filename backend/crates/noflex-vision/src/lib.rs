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
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
