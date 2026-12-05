// SPDX-License-Identifier: AGPL-3.0-only

//! SigLIP 2's image tower: the picture's place in the space it shares with
//! text, which the `noflex-siglip` plugin's text tower embeds queries into.

use std::path::Path;

use image::RgbImage;

use crate::{
    Runner, VisionError, normalize, output,
    preprocess::{self, Normalize},
};

/// The side the base patch-16 model takes.
pub const SIDE: u32 = 224;

/// SigLIP's processor: stretched square (no crop), then -1 to 1.
const NORMALIZE: Normalize = Normalize {
    scale: 1.0 / 255.0,
    mean: [0.5; 3],
    std: [0.5; 3],
    bgr: false,
};

/// The picture's unit vector.
pub async fn embed(
    runner: &dyn Runner,
    model: &Path,
    picture: &RgbImage,
) -> Result<Vec<f32>, VisionError> {
    let input = preprocess::to_tensor(&preprocess::resize(picture, SIDE, SIDE), NORMALIZE);
    let outputs = runner
        .run(model, vec![("pixel_values".into(), input)])
        .await?;
    let pooled = output(&outputs, "pooler_output")?;
    Ok(normalize(pooled.as_f32().unwrap_or_default().to_vec()))
}
