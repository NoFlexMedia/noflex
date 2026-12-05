// SPDX-License-Identifier: AGPL-3.0-only

//! Reading text in pictures with PP-OCRv5: a detector marks where text is,
//! each line is cut out, and the recognizer reads it.
//!
//! Lines are taken as upright boxes, so text set at a steep angle or
//! vertically reads poorly; signs, screenshots and documents read well.

use std::path::Path;

use image::RgbImage;

use crate::{
    Runner, VisionError,
    preprocess::{self, IMAGENET_MEAN, IMAGENET_STD, Normalize},
};

/// The detector's longest side; sides are rounded to its stride.
const DETECT_LIMIT: u32 = 960;
const DETECT_STRIDE: u32 = 32;
/// PaddleOCR's DB post-processing defaults.
const PIXEL_THRESHOLD: f32 = 0.3;
const BOX_THRESHOLD: f32 = 0.6;
const UNCLIP_RATIO: f32 = 1.5;
/// Lines read per picture at most, largest first; past this a picture is a
/// page whose first lines already say what it is.
const MAX_LINES: usize = 60;
const RECOGNIZE_HEIGHT: u32 = 48;
const MAX_RECOGNIZE_WIDTH: u32 = 1600;
/// A line read with less average confidence is dropped as noise.
const MIN_LINE_SCORE: f32 = 0.6;

/// The recognizer's characters, from the `character_dict` list in its
/// `inference.yml`.
#[derive(Debug, Clone)]
pub struct Dictionary(Vec<String>);

impl Dictionary {
    /// Reads the dictionary out of PaddleOCR's `inference.yml`. Only that
    /// list is parsed: one `  - ` item per line, plain or YAML-quoted.
    pub fn from_inference_yml(text: &str) -> Option<Self> {
        let mut lines = text
            .lines()
            .skip_while(|line| line.trim() != "character_dict:");
        lines.next()?;
        let characters: Vec<String> = lines
            .map_while(|line| line.strip_prefix("  - "))
            .map(unquote)
            .collect();
        (!characters.is_empty()).then_some(Self(characters))
    }

    /// The character for a recognizer class: 0 is CTC's blank, the
    /// dictionary follows, and a space comes last.
    fn character(&self, class: usize) -> Option<&str> {
        match class {
            0 => None,
            class if class <= self.0.len() => Some(&self.0[class - 1]),
            class if class == self.0.len() + 1 => Some(" "),
            _ => None,
        }
    }
}

fn unquote(item: &str) -> String {
    if let Some(inner) = item.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        inner.replace("''", "'")
    } else if let Some(inner) = item.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        inner.replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        item.to_string()
    }
}

/// A line of text's box, in the picture's pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

/// The text in `picture`, a line at a time, top to bottom.
pub async fn read(
    runner: &dyn Runner,
    detector: &Path,
    recognizer: &Path,
    dictionary: &Dictionary,
    picture: &RgbImage,
) -> Result<String, VisionError> {
    let (width, height) = picture.dimensions();
    let scale = (DETECT_LIMIT as f32 / width.max(height) as f32).min(1.0);
    let side = |length: u32| {
        (((length as f32 * scale) / DETECT_STRIDE as f32).round() as u32).max(1) * DETECT_STRIDE
    };
    let (detect_width, detect_height) = (side(width), side(height));
    // Paddle reads BGR and normalizes its channels in that order.
    let input = preprocess::to_tensor(
        &preprocess::resize(picture, detect_width, detect_height),
        Normalize {
            scale: 1.0 / 255.0,
            mean: IMAGENET_MEAN,
            std: IMAGENET_STD,
            bgr: true,
        },
    );
    let outputs = runner.run(detector, vec![("x".into(), input)]).await?;
    let map = outputs
        .values()
        .next()
        .and_then(|tensor| tensor.as_f32())
        .ok_or_else(|| VisionError::Output("the detector gave nothing".into()))?;
    if map.len() != (detect_width * detect_height) as usize {
        return Err(VisionError::Output(
            "the detector's map is the wrong size".into(),
        ));
    }
    let mut lines = find_lines(map, detect_width, detect_height);
    lines
        .sort_by_key(|line| std::cmp::Reverse((line.right - line.left) * (line.bottom - line.top)));
    lines.truncate(MAX_LINES);
    let (sx, sy) = (
        width as f32 / detect_width as f32,
        height as f32 / detect_height as f32,
    );
    let mut lines: Vec<Line> = lines
        .into_iter()
        .map(|line| Line {
            left: (line.left as f32 * sx) as u32,
            top: (line.top as f32 * sy) as u32,
            right: ((line.right as f32 * sx).ceil() as u32).min(width),
            bottom: ((line.bottom as f32 * sy).ceil() as u32).min(height),
        })
        .filter(|line| line.right > line.left + 2 && line.bottom > line.top + 2)
        .collect();
    lines.sort_by_key(|line| (line.top / 16, line.left));
    let mut text = Vec::new();
    for line in lines {
        let crop = image::imageops::crop_imm(
            picture,
            line.left,
            line.top,
            line.right - line.left,
            line.bottom - line.top,
        )
        .to_image();
        if let Some(read) = recognize(runner, recognizer, dictionary, &crop).await? {
            text.push(read);
        }
    }
    Ok(text.join("\n"))
}

async fn recognize(
    runner: &dyn Runner,
    model: &Path,
    dictionary: &Dictionary,
    crop: &RgbImage,
) -> Result<Option<String>, VisionError> {
    let (width, height) = crop.dimensions();
    let resized_width = ((RECOGNIZE_HEIGHT as f32 * width as f32 / height as f32).ceil() as u32)
        .clamp(16, MAX_RECOGNIZE_WIDTH);
    let input = preprocess::to_tensor(
        &preprocess::resize(crop, resized_width, RECOGNIZE_HEIGHT),
        Normalize {
            scale: 1.0 / 255.0,
            mean: [0.5; 3],
            std: [0.5; 3],
            bgr: true,
        },
    );
    let outputs = runner.run(model, vec![("x".into(), input)]).await?;
    let probabilities = outputs
        .values()
        .next()
        .ok_or_else(|| VisionError::Output("the recognizer gave nothing".into()))?;
    let classes = *probabilities.shape.last().unwrap_or(&0);
    let values = probabilities.as_f32().unwrap_or_default();
    if classes == 0 || values.len() % classes != 0 {
        return Err(VisionError::Output(
            "the recognizer's output is ragged".into(),
        ));
    }
    Ok(decode_ctc(values, classes, dictionary))
}

/// Greedy CTC: each step's best class, repeats collapsed and blanks
/// dropped. `None` when what's left is empty or too doubtful.
fn decode_ctc(values: &[f32], classes: usize, dictionary: &Dictionary) -> Option<String> {
    let mut text = String::new();
    let mut scores = Vec::new();
    let mut previous = 0;
    for step in values.chunks_exact(classes) {
        let (class, score) = step
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        if class != previous
            && let Some(character) = dictionary.character(class)
        {
            text.push_str(character);
            scores.push(score);
        }
        previous = class;
    }
    let text = text.trim().to_string();
    let mean = scores.iter().sum::<f32>() / scores.len().max(1) as f32;
    (!text.is_empty() && mean >= MIN_LINE_SCORE).then_some(text)
}

/// DB's post-processing, with upright boxes: each connected region of the
/// thresholded map whose mean probability clears [`BOX_THRESHOLD`],
/// grown by the unclip distance the detector was trained to shrink by.
fn find_lines(map: &[f32], width: u32, height: u32) -> Vec<Line> {
    let (w, h) = (width as usize, height as usize);
    let mut seen = vec![false; w * h];
    let mut lines = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if seen[start] || map[start] <= PIXEL_THRESHOLD {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        let (mut sum, mut count) = (0.0f32, 0usize);
        while let Some(index) = stack.pop() {
            let (x, y) = (index % w, index / w);
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
            sum += map[index];
            count += 1;
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                    continue;
                }
                let next = ny as usize * w + nx as usize;
                if !seen[next] && map[next] > PIXEL_THRESHOLD {
                    seen[next] = true;
                    stack.push(next);
                }
            }
        }
        let (box_width, box_height) = ((right - left + 1) as f32, (bottom - top + 1) as f32);
        if count < 6 || box_width.min(box_height) < 3.0 || sum / (count as f32) < BOX_THRESHOLD {
            continue;
        }
        let grow =
            (box_width * box_height * UNCLIP_RATIO / (2.0 * (box_width + box_height))).round();
        lines.push(Line {
            left: (left as f32 - grow).max(0.0) as u32,
            top: (top as f32 - grow).max(0.0) as u32,
            right: ((right + 1) as f32 + grow).min(w as f32) as u32,
            bottom: ((bottom + 1) as f32 + grow).min(h as f32) as u32,
        });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const YML: &str = "PostProcess:\n  name: CTCLabelDecode\n  character_dict:\n  - a\n  - b\n  - ''''\n  - '#'\nPreProcess: {}\n";

    #[test]
    fn the_dictionary_reads_plain_and_quoted_items() {
        let dictionary = Dictionary::from_inference_yml(YML).unwrap();
        assert_eq!(dictionary.0, ["a", "b", "'", "#"]);
        assert_eq!(dictionary.character(0), None);
        assert_eq!(dictionary.character(1), Some("a"));
        assert_eq!(dictionary.character(5), Some(" "));
    }

    #[test]
    fn ctc_collapses_repeats_and_drops_blanks() {
        let dictionary = Dictionary::from_inference_yml(YML).unwrap();
        // a a _ a b b _ b  →  "aabb": a blank splits a repeat.
        let steps = [1, 1, 0, 1, 2, 2, 0, 2];
        let mut values = vec![0.0; steps.len() * 6];
        for (step, class) in steps.iter().enumerate() {
            values[step * 6 + class] = 0.9;
        }
        assert_eq!(decode_ctc(&values, 6, &dictionary).as_deref(), Some("aabb"));
    }

    #[test]
    fn regions_become_grown_boxes() {
        let (w, h) = (40, 20);
        let mut map = vec![0.0; w * h];
        for y in 8..12 {
            for x in 10..30 {
                map[y * w + x] = 0.9;
            }
        }
        // One stray pixel is noise.
        map[2 * w + 2] = 0.9;
        let lines = find_lines(&map, w as u32, h as u32);
        assert_eq!(lines.len(), 1);
        let line = lines[0];
        assert!(line.left < 10 && line.right > 30 && line.top < 8 && line.bottom > 12);
    }
}
