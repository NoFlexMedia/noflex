// SPDX-License-Identifier: AGPL-3.0-only

//! Telling one dog or cat from another: Open Noodle's pet-recognition
//! model embeds the whole animal, cut out by its detected box.

use std::path::Path;

use image::RgbImage;

use crate::{
    Runner, VisionError, normalize,
    objects::Object,
    output,
    preprocess::{self, Normalize},
};

const SIDE: u32 = 224;
/// Room left around the box, as the training crops had.
const MARGIN: f32 = 0.05;

/// The animal's unit vector.
pub async fn embed(
    runner: &dyn Runner,
    model: &Path,
    picture: &RgbImage,
    animal: &Object,
) -> Result<Vec<f32>, VisionError> {
    let crop = preprocess::crop(
        picture,
        animal.x - animal.width * MARGIN,
        animal.y - animal.height * MARGIN,
        animal.width * (1.0 + 2.0 * MARGIN),
        animal.height * (1.0 + 2.0 * MARGIN),
    );
    let input = preprocess::to_tensor(&preprocess::resize(&crop, SIDE, SIDE), Normalize::IMAGENET);
    let outputs = runner.run(model, vec![("input".into(), input)]).await?;
    let vector = output(&outputs, "embedding")?;
    Ok(normalize(vector.as_f32().unwrap_or_default().to_vec()))
}

/// How usable an animal's crop is for telling it apart: its confidence and
/// how much of the picture it fills.
pub fn quality(animal: &Object, picture: &RgbImage) -> f32 {
    let side = (animal.width * picture.width() as f32).min(animal.height * picture.height() as f32);
    animal.score * ((side - 48.0) / (192.0 - 48.0)).clamp(0.0, 1.0)
}
