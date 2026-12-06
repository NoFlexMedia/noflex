// SPDX-License-Identifier: AGPL-3.0-only

//! Faces: YuNet finds them with five landmarks, each is aligned to the
//! ArcFace template from those, and the face model embeds the aligned crop.

use std::path::Path;

use image::RgbImage;

use crate::{
    Runner, VisionError, normalize, output,
    preprocess::{self, Normalize},
};

/// The side of YuNet's fixed input.
const DETECT_SIDE: u32 = 640;
/// YuNet's feature strides, finest first; its outputs are named for them.
const STRIDES: [u32; 3] = [8, 16, 32];
/// OpenCV's default is 0.9, which misses faces turned from the camera that
/// are still worth grouping; they come back with a low quality instead.
const SCORE_THRESHOLD: f32 = 0.75;
const NMS_IOU: f32 = 0.3;
/// The aligned crop's side, and where the landmarks go in it (ArcFace's
/// template, which the face model was trained on).
pub const ALIGNED_SIDE: u32 = 112;
const TEMPLATE: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];
/// Faces smaller than this, in pixels of the picture, carry too little to
/// tell anyone apart.
const MIN_SIDE: f32 = 20.0;
/// A face this big or bigger is as clear as size makes it.
const CLEAR_SIDE: f32 = 80.0;

/// A face found in a picture, in the picture's pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// The eyes, the nose, and the mouth's corners, left to right as seen.
    pub landmarks: [[f32; 2]; 5],
    pub score: f32,
}

impl Face {
    /// How well this face can tell someone apart, 0 to 1: its confidence,
    /// how big it is, and how squarely it faces the camera.
    pub fn quality(&self) -> f32 {
        let side = self.width.min(self.height);
        let size = ((side - MIN_SIDE) / (CLEAR_SIDE - MIN_SIDE)).clamp(0.0, 1.0);
        let [left, right, nose, ..] = self.landmarks;
        let span = right[0] - left[0];
        let frontal = if span <= 0.0 {
            0.0
        } else {
            (1.0 - 2.0 * ((nose[0] - left[0]) / span - 0.5).abs()).clamp(0.0, 1.0)
        };
        self.score * size * frontal.sqrt()
    }

    /// Whether the face is big enough to embed at all.
    pub fn embeddable(&self) -> bool {
        self.width.min(self.height) >= MIN_SIDE
    }
}

/// Every face in `picture`, most confident first.
pub async fn detect(
    runner: &dyn Runner,
    model: &Path,
    picture: &RgbImage,
) -> Result<Vec<Face>, VisionError> {
    let (square, back) = preprocess::letterbox(picture, DETECT_SIDE);
    // YuNet takes OpenCV's blob: BGR, 0–255, nothing subtracted.
    let input = preprocess::to_tensor(
        &square,
        Normalize {
            scale: 1.0,
            mean: [0.0; 3],
            std: [1.0; 3],
            bgr: true,
        },
    );
    let outputs = runner.run(model, vec![("input".into(), input)]).await?;
    let mut faces = Vec::new();
    for stride in STRIDES {
        let get = |kind: &str| {
            output(&outputs, &format!("{kind}_{stride}")).map(|t| t.as_f32().unwrap_or_default())
        };
        let (cls, obj, bbox, kps) = (get("cls")?, get("obj")?, get("bbox")?, get("kps")?);
        let columns = (DETECT_SIDE / stride) as usize;
        let cells = columns * columns;
        if cls.len() < cells
            || obj.len() < cells
            || bbox.len() < cells * 4
            || kps.len() < cells * 10
        {
            return Err(VisionError::Output(format!(
                "YuNet stride {stride} is short"
            )));
        }
        let stride = stride as f32;
        for cell in 0..cells {
            let score = (cls[cell].clamp(0.0, 1.0) * obj[cell].clamp(0.0, 1.0)).sqrt();
            if score < SCORE_THRESHOLD {
                continue;
            }
            let (column, row) = ((cell % columns) as f32, (cell / columns) as f32);
            let b = &bbox[cell * 4..cell * 4 + 4];
            let (cx, cy) = ((column + b[0]) * stride, (row + b[1]) * stride);
            let (w, h) = (b[2].exp() * stride, b[3].exp() * stride);
            let k = &kps[cell * 10..cell * 10 + 10];
            let mut landmarks = [[0.0; 2]; 5];
            for (n, point) in landmarks.iter_mut().enumerate() {
                *point = [
                    (k[2 * n] + column) * stride * back,
                    (k[2 * n + 1] + row) * stride * back,
                ];
            }
            faces.push(Face {
                x: (cx - w / 2.0) * back,
                y: (cy - h / 2.0) * back,
                width: w * back,
                height: h * back,
                landmarks,
                score,
            });
        }
    }
    Ok(suppress(faces))
}

/// Non-maximum suppression: the most confident of overlapping faces.
fn suppress(mut faces: Vec<Face>) -> Vec<Face> {
    faces.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Face> = Vec::new();
    for face in faces {
        if kept.iter().all(|other| iou(&face, other) < NMS_IOU) {
            kept.push(face);
        }
    }
    kept
}

fn iou(a: &Face, b: &Face) -> f32 {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    let overlap = (right - left).max(0.0) * (bottom - top).max(0.0);
    overlap / (a.width * a.height + b.width * b.height - overlap).max(f32::EPSILON)
}

/// The similarity transform (scale, rotation, shift) taking `from` onto `to`
/// with the least squared error, as `[a, b, tx, ty]` for
/// `x' = a·x − b·y + tx`, `y' = b·x + a·y + ty`.
pub fn similarity(from: &[[f32; 2]; 5], to: &[[f32; 2]; 5]) -> [f32; 4] {
    let mean = |points: &[[f32; 2]; 5]| {
        let (sx, sy) = points
            .iter()
            .fold((0.0, 0.0), |(x, y), p| (x + p[0], y + p[1]));
        [sx / 5.0, sy / 5.0]
    };
    let (mf, mt) = (mean(from), mean(to));
    let (mut dot, mut cross, mut norm) = (0.0, 0.0, 0.0);
    for (f, t) in from.iter().zip(to) {
        let (fx, fy) = (f[0] - mf[0], f[1] - mf[1]);
        let (tx, ty) = (t[0] - mt[0], t[1] - mt[1]);
        dot += fx * tx + fy * ty;
        cross += fx * ty - fy * tx;
        norm += fx * fx + fy * fy;
    }
    let (a, b) = if norm > 0.0 {
        (dot / norm, cross / norm)
    } else {
        (1.0, 0.0)
    };
    [
        a,
        b,
        mt[0] - (a * mf[0] - b * mf[1]),
        mt[1] - (b * mf[0] + a * mf[1]),
    ]
}

/// The face cut out and turned so its landmarks sit on the template.
pub fn align(picture: &RgbImage, face: &Face) -> RgbImage {
    let [a, b, tx, ty] = similarity(&face.landmarks, &TEMPLATE);
    let scale = a * a + b * b;
    RgbImage::from_fn(ALIGNED_SIDE, ALIGNED_SIDE, |u, v| {
        // The inverse transform finds where each crop pixel comes from.
        let (dx, dy) = (u as f32 - tx, v as f32 - ty);
        let x = (a * dx + b * dy) / scale;
        let y = (-b * dx + a * dy) / scale;
        let [r, g, bl] = preprocess::sample(picture, x, y);
        image::Rgb([r as u8, g as u8, bl as u8])
    })
}

/// What a face model calls its input and output, and how it wants the
/// aligned crop's pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Embedder {
    /// The graph's input, `[batch, 3, 112, 112]`.
    pub input: &'static str,
    /// The graph's vector, before it's scaled to unit length.
    pub output: &'static str,
    pub normalize: Normalize,
}

/// (pixel − 127.5) / 127.5, RGB, as ArcFace-style models are trained.
const HALF: Normalize = Normalize {
    scale: 1.0 / 127.5,
    mean: [1.0; 3],
    std: [1.0; 3],
    bgr: false,
};

/// CVLface KP-RPE ViT-B with its DFA aligner, OpenKiwi's export.
pub const KPRPE: Embedder = Embedder {
    input: "data",
    output: "embedding",
    normalize: HALF,
};

/// The face model's unit vector for an aligned crop.
pub async fn embed(
    runner: &dyn Runner,
    model: &Path,
    embedder: &Embedder,
    aligned: &RgbImage,
) -> Result<Vec<f32>, VisionError> {
    let input = preprocess::to_tensor(aligned, embedder.normalize);
    let outputs = runner
        .run(model, vec![(embedder.input.into(), input)])
        .await?;
    let vector = output(&outputs, embedder.output)?;
    Ok(normalize(vector.as_f32().unwrap_or_default().to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(x: f32, score: f32) -> Face {
        Face {
            x,
            y: 0.0,
            width: 100.0,
            height: 100.0,
            landmarks: TEMPLATE,
            score,
        }
    }

    #[test]
    fn similarity_recovers_a_known_transform() {
        // Rotate 30°, scale by 2, shift by (5, -3).
        let (a, b) = (
            2.0 * 30f32.to_radians().cos(),
            2.0 * 30f32.to_radians().sin(),
        );
        let moved = TEMPLATE.map(|[x, y]| [a * x - b * y + 5.0, b * x + a * y - 3.0]);
        let found = similarity(&TEMPLATE, &moved);
        for (got, want) in found.iter().zip([a, b, 5.0, -3.0]) {
            assert!((got - want).abs() < 1e-3, "{found:?}");
        }
    }

    #[test]
    fn aligning_a_face_on_the_template_leaves_it_in_place() {
        let picture = RgbImage::from_fn(112, 112, |x, y| image::Rgb([x as u8, y as u8, 0]));
        let aligned = align(&picture, &face(0.0, 1.0));
        assert_eq!(aligned.get_pixel(40, 70).0, [40, 70, 0]);
    }

    #[test]
    fn overlapping_faces_keep_the_most_confident() {
        let kept = suppress(vec![face(0.0, 0.8), face(10.0, 0.95), face(300.0, 0.9)]);
        let scores: Vec<f32> = kept.iter().map(|f| f.score).collect();
        assert_eq!(scores, [0.95, 0.9]);
    }

    #[test]
    fn quality_falls_for_small_and_turned_faces() {
        let clear = face(0.0, 1.0);
        assert!(clear.quality() > 0.95);
        let small = Face {
            width: 30.0,
            height: 30.0,
            ..clear.clone()
        };
        assert!(small.quality() < 0.3);
        let mut turned = clear.clone();
        turned.landmarks[2][0] = turned.landmarks[1][0];
        assert!(turned.quality() < 0.1);
    }
}
