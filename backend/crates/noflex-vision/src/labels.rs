// SPDX-License-Identifier: AGPL-3.0-only

//! A photo's labels: what RF-DETR saw in it, and what it is, from what the
//! file and its text say.

use crate::objects::Object;

/// Confidence a COCO class needs to label the whole photo.
const MIN_LABEL_SCORE: f32 = 0.6;
/// Characters of text that make a picture without people a document.
const DOCUMENT_CHARS: usize = 120;

/// What's known of a photo besides its pixels.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts<'a> {
    /// Whether the file names the camera that made it.
    pub camera: bool,
    pub lens: Option<&'a str>,
    pub file_name: Option<&'a str>,
    /// Characters of text read from it.
    pub text_chars: usize,
}

/// The photo's labels as `(slug, display)`, sorted by slug.
pub fn labels(facts: Facts<'_>, objects: &[Object]) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = objects
        .iter()
        .filter(|object| object.score >= MIN_LABEL_SCORE)
        .map(|object| match object.label {
            "person" => ("people".to_string(), "People".to_string()),
            label => (label.replace(' ', "-"), capitalized(label)),
        })
        .collect();
    let name = facts.file_name.map(str::to_lowercase).unwrap_or_default();
    // A camera writes its make and model; a screen grab names itself or is a
    // PNG nothing wrote either into.
    if name.contains("screenshot")
        || name.contains("screen shot")
        || (!facts.camera && name.ends_with(".png"))
    {
        found.push(("screenshot".into(), "Screenshot".into()));
    }
    // Phones name their front lens in EXIF (`iPhone 15 front camera …`).
    if facts
        .lens
        .is_some_and(|lens| lens.to_lowercase().contains("front"))
    {
        found.push(("selfie".into(), "Selfie".into()));
    }
    let people = objects
        .iter()
        .any(|object| object.label == "person" && object.score >= MIN_LABEL_SCORE);
    if facts.text_chars >= DOCUMENT_CHARS && !people {
        found.push(("document".into(), "Document".into()));
    }
    found.sort();
    found.dedup();
    found
}

fn capitalized(label: &str) -> String {
    let mut characters = label.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().chain(characters).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(label: &'static str, score: f32) -> Object {
        Object {
            label,
            score,
            x: 0.0,
            y: 0.0,
            width: 0.5,
            height: 0.5,
        }
    }

    fn slugs(found: Vec<(String, String)>) -> Vec<String> {
        found.into_iter().map(|(slug, _)| slug).collect()
    }

    #[test]
    fn confident_objects_label_the_photo_once() {
        let found = labels(
            Facts {
                camera: true,
                ..Facts::default()
            },
            &[
                object("dog", 0.9),
                object("dog", 0.8),
                object("person", 0.7),
                object("cat", 0.3),
            ],
        );
        assert_eq!(
            found,
            [
                ("dog".into(), "Dog".into()),
                ("people".into(), "People".into())
            ]
        );
    }

    #[test]
    fn screenshots_selfies_and_documents_come_from_the_file() {
        let grab = Facts {
            camera: false,
            file_name: Some("IMG_0001.PNG"),
            text_chars: 300,
            ..Facts::default()
        };
        assert_eq!(slugs(labels(grab, &[])), ["document", "screenshot"]);
        let selfie = Facts {
            camera: true,
            lens: Some("iPhone 15 front camera 2.69mm f/1.9"),
            ..Facts::default()
        };
        assert_eq!(
            slugs(labels(selfie, &[object("person", 0.9)])),
            ["people", "selfie"]
        );
        let photo = Facts {
            camera: true,
            file_name: Some("beach.png"),
            ..Facts::default()
        };
        assert!(labels(photo, &[]).is_empty());
    }
}
