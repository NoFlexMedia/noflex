// SPDX-License-Identifier: AGPL-3.0-only

//! RF-DETR: COCO's things, with boxes. Its animals are what pets are cut
//! from, and its classes become a photo's labels.

use std::path::Path;

use image::RgbImage;

use crate::{
    Runner, VisionError, output,
    preprocess::{self, Normalize},
};

/// The side the nano model takes: a plain squash, not letterboxed.
const SIDE: u32 = 384;
/// Below this a query's best class is noise.
pub const MIN_SCORE: f32 = 0.5;

/// COCO's names by its 91-slot category id; the gaps are ids COCO retired.
const COCO: [&str; 91] = [
    "",
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "",
    "backpack",
    "umbrella",
    "",
    "",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "",
    "dining table",
    "",
    "",
    "toilet",
    "",
    "tv",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair drier",
    "toothbrush",
];

/// Something found in a picture; the box is fractions of its sides.
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub label: &'static str,
    pub score: f32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Object {
    /// A dog or a cat: what the pet model tells apart.
    pub fn is_pet(&self) -> bool {
        matches!(self.label, "dog" | "cat")
    }
}

/// What's in `picture` at [`MIN_SCORE`] or better, most confident first.
pub async fn detect(
    runner: &dyn Runner,
    model: &Path,
    picture: &RgbImage,
) -> Result<Vec<Object>, VisionError> {
    let input = preprocess::to_tensor(
        &preprocess::resize(picture, SIDE, SIDE),
        Normalize::IMAGENET,
    );
    let outputs = runner.run(model, vec![("input".into(), input)]).await?;
    let boxes = output(&outputs, "dets")?.as_f32().unwrap_or_default();
    let logits = output(&outputs, "labels")?;
    let classes = *logits.shape.last().unwrap_or(&0);
    let logits = logits.as_f32().unwrap_or_default();
    if classes != COCO.len() || boxes.len() / 4 != logits.len() / classes {
        return Err(VisionError::Output(
            "RF-DETR's outputs don't line up".into(),
        ));
    }
    Ok(decode(boxes, logits))
}

/// The queries' best classes; each query is one object already, so there's
/// nothing to suppress.
fn decode(boxes: &[f32], logits: &[f32]) -> Vec<Object> {
    let sigmoid = |x: f32| 1.0 / (1.0 + (-x).exp());
    let mut found: Vec<Object> = boxes
        .as_chunks::<4>()
        .0
        .iter()
        .zip(logits.as_chunks::<{ COCO.len() }>().0)
        .filter_map(|(b, scores)| {
            let (class, logit) = scores
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))?;
            let score = sigmoid(*logit);
            let label = COCO[class];
            (score >= MIN_SCORE && !label.is_empty()).then(|| Object {
                label,
                score,
                x: (b[0] - b[2] / 2.0).clamp(0.0, 1.0),
                y: (b[1] - b[3] / 2.0).clamp(0.0, 1.0),
                width: b[2].clamp(0.0, 1.0),
                height: b[3].clamp(0.0, 1.0),
            })
        })
        .collect();
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_decode_to_their_best_class_above_the_threshold() {
        let mut logits = vec![-9.0; COCO.len() * 2];
        logits[18] = 3.0; // a dog
        logits[COCO.len() + 17] = -1.0; // a cat, too doubtful
        let boxes = [0.5, 0.5, 0.2, 0.4, 0.1, 0.1, 0.1, 0.1];
        let found = decode(&boxes, &logits);
        assert_eq!(found.len(), 1);
        let dog = &found[0];
        assert_eq!(dog.label, "dog");
        assert!(dog.is_pet());
        assert!((dog.x - 0.4).abs() < 1e-6 && (dog.y - 0.3).abs() < 1e-6);
    }

    #[test]
    fn coco_ids_land_on_their_names() {
        assert_eq!(COCO[1], "person");
        assert_eq!(COCO[17], "cat");
        assert_eq!(COCO[18], "dog");
        assert_eq!(COCO[90], "toothbrush");
    }
}
