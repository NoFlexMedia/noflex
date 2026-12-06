// SPDX-License-Identifier: AGPL-3.0-only

//! Runs every Photos model over pictures on disk and prints what each saw
//! and how long it took, for checking a model pin and measuring a host:
//!
//! ```sh
//! cargo run -p noflex-vision --example analyse -- <assets dir> <picture>...
//! ```
//!
//! `<assets dir>` is laid out as `cargo xtask model-fetch` lays it out.

use std::{collections::HashMap, path::Path, sync::Arc, time::Instant};

use async_trait::async_trait;
use noflex_plugin_host::{
    Inference, InferenceConfig, InferenceDevice,
    inference::{Needs, Workload},
};
use noflex_vision::{
    Runner, Tensor, VisionError, faces, labels, objects, ocr, pets, phash, siglip,
};

/// Every model here runs as this one workload.
const WORKLOAD: Workload = Workload {
    id: "vision.example",
    label: "Vision example",
    description: "A noflex-vision example's models.",
    needs: Needs::ANY,
};

struct Host(Arc<Inference>);

#[async_trait]
impl Runner for Host {
    async fn run(
        &self,
        model: &Path,
        inputs: Vec<(String, Tensor)>,
    ) -> Result<HashMap<String, Tensor>, VisionError> {
        self.0
            .run(WORKLOAD.id, Needs::ANY, model, inputs)
            .await
            .map_err(|e| VisionError::Model(e.to_string()))
    }
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let assets = std::path::PathBuf::from(args.next().expect("an assets dir"));
    let device = match std::env::var("DEVICE").as_deref() {
        Ok("gpu") => InferenceDevice::Gpu,
        _ => InferenceDevice::Cpu,
    };
    let inference = Arc::new(Inference::new(InferenceConfig::default()));
    inference.register_workload(WORKLOAD, Some(device));
    let host = Host(inference.clone());
    let dictionary = ocr::Dictionary::from_inference_yml(
        &std::fs::read_to_string(assets.join("pp-ocrv5-mobile-rec/inference.yml"))
            .expect("the OCR dictionary"),
    )
    .expect("a dictionary");
    let model = |path: &str| assets.join(path);
    // Every face's and pet's vector, to print how alike they are at the end.
    let mut seen: Vec<(String, Vec<f32>)> = Vec::new();
    for path in args {
        let short = Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let picture = image::open(&path).expect("a picture").to_rgb8();
        let picture = if picture.width().max(picture.height()) > 2048 {
            image::DynamicImage::ImageRgb8(picture)
                .resize(2048, 2048, image::imageops::FilterType::Triangle)
                .to_rgb8()
        } else {
            picture
        };
        println!("== {path} {}x{}", picture.width(), picture.height());
        let started = Instant::now();
        let vector = siglip::embed(
            &host,
            &model("siglip2-base-p16-224/vision_model.onnx"),
            &picture,
        )
        .await
        .expect("siglip");
        let semantic = started.elapsed();
        let started = Instant::now();
        let found = faces::detect(
            &host,
            &model("yunet/face_detection_yunet_2023mar.onnx"),
            &picture,
        )
        .await
        .expect("faces");
        let detecting = started.elapsed();
        let started = Instant::now();
        for face in found.iter().filter(|face| face.embeddable()) {
            let aligned = faces::align(&picture, face);
            let vector = faces::embed(
                &host,
                &model("kprpe-vitb-dfa/kprpe-vitb-dfa.onnx"),
                &faces::KPRPE,
                &aligned,
            )
            .await
            .expect("face vector");
            println!(
                "  face {:.0},{:.0} {:.0}x{:.0} score {:.2} quality {:.2} |v| {}",
                face.x,
                face.y,
                face.width,
                face.height,
                face.score,
                face.quality(),
                vector.len()
            );
            seen.push((format!("{short}@{:.0}", face.x), vector));
        }
        let embedding_faces = started.elapsed();
        let started = Instant::now();
        let things = objects::detect(&host, &model("rfdetr-nano/model.onnx"), &picture)
            .await
            .expect("objects");
        let detecting_objects = started.elapsed();
        for thing in &things {
            println!("  {} {:.2}", thing.label, thing.score);
            if thing.is_pet() {
                let vector = pets::embed(
                    &host,
                    &model("pet-recognition-small/model.onnx"),
                    &picture,
                    thing,
                )
                .await
                .expect("pet vector");
                println!(
                    "    pet vector {} quality {:.2}",
                    vector.len(),
                    pets::quality(thing, &picture)
                );
                seen.push((format!("{short}:{}", thing.label), vector));
            }
        }
        let started = Instant::now();
        let text = ocr::read(
            &host,
            &model("pp-ocrv5-mobile-det/inference.onnx"),
            &model("pp-ocrv5-mobile-rec/inference.onnx"),
            &dictionary,
            &picture,
        )
        .await
        .expect("ocr");
        let reading = started.elapsed();
        let hash = phash::phash(&picture);
        let found_labels = labels::labels(
            labels::Facts {
                camera: true,
                text_chars: text.chars().count(),
                ..labels::Facts::default()
            },
            &things,
        );
        println!("  text: {:?}", text.replace('\n', " | "));
        println!(
            "  labels: {found_labels:?} phash {hash:016x} |v| {}",
            vector.len()
        );
        println!(
            "  ms: semantic {} faces {}+{} objects {} ocr {}",
            semantic.as_millis(),
            detecting.as_millis(),
            embedding_faces.as_millis(),
            detecting_objects.as_millis(),
            reading.as_millis()
        );
    }
    for (name, vector) in &seen {
        let alike: Vec<String> = seen
            .iter()
            .filter(|(other, _)| other != name)
            .map(|(other, v)| (other, noflex_vision::dot(vector, v)))
            .filter(|(_, similarity)| *similarity > 0.2)
            .map(|(other, similarity)| format!("{other} {similarity:.2}"))
            .collect();
        println!("{name}: {}", alike.join(", "));
    }
    let in_use = inference
        .workload(WORKLOAD.id)
        .and_then(|status| status.in_use)
        .map(|in_use| in_use.to_string());
    println!("device: {in_use:?}");
}
