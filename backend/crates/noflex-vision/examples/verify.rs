// SPDX-License-Identifier: AGPL-3.0-only

//! Measures a face model on LFW-style verification pairs, through the same
//! detection and alignment Photos runs, for comparing face pins and setting
//! their clustering thresholds:
//!
//! ```sh
//! cargo run -p noflex-vision --example verify -- \
//!     <assets dir> <face model> <benchmark dir>...
//! ```
//!
//! `<face model>` is a pinned face model's dir (see [`MODELS`]). Each
//! benchmark dir holds `img/` and `pairs.txt`, one pair a line:
//! `<fold> <1 if the same person, else 0> <image> <image>`. YuNet's
//! landmarks are kept in `landmarks.tsv` beside them, so each picture is
//! detected once whatever model is measured. `THREADS` sets ONNX Runtime's
//! threads per run (4).

use std::{
    collections::HashMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use noflex_plugin_host::{
    Inference, InferenceConfig,
    inference::{Needs, Workload},
};
use noflex_vision::{
    Runner, Tensor, VisionError,
    faces::{self, Embedder, Face},
};

/// Each face model by its pinned dir: its graph and how it's fed. A
/// candidate is measured by adding it here.
const MODELS: &[(&str, &str, Embedder)] = &[(
    "kprpe-vitb-dfa",
    "kprpe-vitb-dfa/kprpe-vitb-dfa.onnx",
    faces::KPRPE,
)];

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

struct Pair {
    fold: u32,
    same: bool,
    a: String,
    b: String,
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let assets = PathBuf::from(args.next().expect("an assets dir"));
    let name = args.next().expect("a face model");
    let (_, file, embedder) = MODELS
        .iter()
        .find(|(dir, ..)| *dir == name)
        .unwrap_or_else(|| panic!("no face model called {name}"));
    let threads = std::env::var("THREADS")
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(4);
    let inference = Arc::new(Inference::new(InferenceConfig {
        threads,
        ..InferenceConfig::default()
    }));
    inference.register_workload(WORKLOAD, None);
    let host = Host(inference);
    let yunet = assets.join("yunet/face_detection_yunet_2023mar.onnx");
    let model = assets.join(file);
    println!("{name}, {threads} threads");
    for bench in args.map(PathBuf::from) {
        let pairs = read_pairs(&bench.join("pairs.txt"));
        let landmarks = landmarks(&host, &yunet, &bench, &pairs).await;
        let mut vectors: HashMap<&str, Vec<f32>> = HashMap::new();
        let mut spent = Duration::ZERO;
        let mut missed = 0;
        for image in pairs.iter().flat_map(|p| [&p.a, &p.b]) {
            if vectors.contains_key(image.as_str()) {
                continue;
            }
            let vector = match &landmarks[image] {
                Some(face) => {
                    let picture = image::open(bench.join("img").join(image))
                        .expect("a picture")
                        .to_rgb8();
                    let aligned = faces::align(&picture, face);
                    let started = Instant::now();
                    let vector = faces::embed(&host, &model, embedder, &aligned)
                        .await
                        .expect("a face vector");
                    spent += started.elapsed();
                    vector
                }
                // Missed faces count against every model alike.
                None => {
                    missed += 1;
                    Vec::new()
                }
            };
            vectors.insert(image, vector);
        }
        let scores: Vec<(u32, bool, f32)> = pairs
            .iter()
            .map(|p| {
                let (a, b) = (&vectors[p.a.as_str()], &vectors[p.b.as_str()]);
                let cosine = if a.is_empty() || b.is_empty() {
                    0.0
                } else {
                    noflex_vision::dot(a, b)
                };
                (p.fold, p.same, cosine)
            })
            .collect();
        let embedded = vectors.len() - missed;
        report(&bench, &scores, embedded, missed, spent);
        groups(&vectors);
    }
}

fn read_pairs(path: &Path) -> Vec<Pair> {
    std::fs::read_to_string(path)
        .expect("pairs.txt")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut words = line.split_whitespace();
            let mut next = || words.next().expect("four fields").to_string();
            Pair {
                fold: next().parse().expect("a fold"),
                same: next() == "1",
                a: next(),
                b: next(),
            }
        })
        .collect()
}

/// The face nearest the middle of each picture, as LFW-style crops centre
/// theirs, detected once and kept in `landmarks.tsv`.
async fn landmarks(
    host: &Host,
    yunet: &Path,
    bench: &Path,
    pairs: &[Pair],
) -> HashMap<String, Option<Face>> {
    let cache = bench.join("landmarks.tsv");
    let mut found: HashMap<String, Option<Face>> = std::fs::read_to_string(&cache)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (image, numbers) = line.split_once('\t')?;
            let n: Vec<f32> = numbers
                .split_whitespace()
                .filter_map(|n| n.parse().ok())
                .collect();
            let face = (n.len() == 15).then(|| Face {
                x: n[0],
                y: n[1],
                width: n[2],
                height: n[3],
                landmarks: std::array::from_fn(|i| [n[5 + 2 * i], n[6 + 2 * i]]),
                score: n[4],
            });
            Some((image.to_string(), face))
        })
        .collect();
    let before = found.len();
    for image in pairs.iter().flat_map(|p| [&p.a, &p.b]) {
        if found.contains_key(image) {
            continue;
        }
        let picture = image::open(bench.join("img").join(image))
            .expect("a picture")
            .to_rgb8();
        let (cx, cy) = (picture.width() as f32 / 2.0, picture.height() as f32 / 2.0);
        let faces = faces::detect(host, yunet, &picture).await.expect("YuNet");
        let nearest = faces.into_iter().filter(Face::embeddable).min_by(|a, b| {
            let off =
                |f: &Face| (f.x + f.width / 2.0 - cx).powi(2) + (f.y + f.height / 2.0 - cy).powi(2);
            off(a).total_cmp(&off(b))
        });
        found.insert(image.clone(), nearest);
    }
    if found.len() != before {
        let mut out = String::new();
        for (image, face) in &found {
            write!(out, "{image}\t").unwrap();
            if let Some(f) = face {
                write!(out, "{} {} {} {} {}", f.x, f.y, f.width, f.height, f.score).unwrap();
                for [x, y] in f.landmarks {
                    write!(out, " {x} {y}").unwrap();
                }
            }
            out.push('\n');
        }
        std::fs::write(&cache, out).expect("landmarks.tsv");
    }
    found
}

/// Ten-fold accuracy (each fold judged at the threshold best on the other
/// nine), TAR at a FAR of 1e-3, and where each side's cosines fall.
fn report(
    bench: &Path,
    scores: &[(u32, bool, f32)],
    embedded: usize,
    missed: usize,
    spent: Duration,
) {
    let accuracy_at = |pairs: &[&(u32, bool, f32)], threshold: f32| {
        let right = pairs
            .iter()
            .filter(|(_, same, cosine)| (*cosine >= threshold) == *same)
            .count();
        right as f32 / pairs.len().max(1) as f32
    };
    let mut folds: Vec<u32> = scores.iter().map(|s| s.0).collect();
    folds.sort_unstable();
    folds.dedup();
    let candidates: Vec<f32> = (-100..=100).map(|t| t as f32 / 100.0).collect();
    let mut accuracies = Vec::new();
    for fold in &folds {
        let (test, train): (Vec<_>, Vec<_>) = scores.iter().partition(|s| s.0 == *fold);
        let best = candidates
            .iter()
            .copied()
            .max_by(|a, b| accuracy_at(&train, *a).total_cmp(&accuracy_at(&train, *b)))
            .unwrap_or(0.0);
        accuracies.push(accuracy_at(&test, best));
    }
    let accuracy = accuracies.iter().sum::<f32>() / accuracies.len().max(1) as f32;
    let sorted = |same: bool| {
        let mut v: Vec<f32> = scores.iter().filter(|s| s.1 == same).map(|s| s.2).collect();
        v.sort_by(f32::total_cmp);
        v
    };
    let (positives, negatives) = (sorted(true), sorted(false));
    let at = |v: &[f32], q: f32| v[((v.len() - 1) as f32 * q).round() as usize];
    // The threshold one negative in a thousand passes.
    let far = at(&negatives, 0.999);
    let tar = positives.iter().filter(|c| **c > far).count() as f32 / positives.len() as f32;
    println!(
        "{}: accuracy {:.2}% TAR@FAR=1e-3 {:.2}% (at {far:.3}); \
         same p1/p5/p50 {:.2}/{:.2}/{:.2}, different p99/p99.9/max {:.2}/{:.2}/{:.2}; \
         {embedded} faces, {missed} missed, {:.1} ms a face",
        bench.file_name().unwrap_or_default().to_string_lossy(),
        accuracy * 100.0,
        tar * 100.0,
        at(&positives, 0.01),
        at(&positives, 0.05),
        at(&positives, 0.5),
        at(&negatives, 0.99),
        far,
        negatives.last().copied().unwrap_or_default(),
        spent.as_secs_f64() * 1000.0 / embedded.max(1) as f64,
    );
}

/// How DBSCAN groups every picture's face at a range of `neighbour`
/// thresholds, as pairs: of those put together, the share that are one
/// person (precision), and of each person's, the share put together
/// (recall). An image is named `<person>_<number>.jpg`.
fn groups(vectors: &HashMap<&str, Vec<f32>>) {
    let person = |image: &str| {
        let stem = image.rsplit_once('.').map_or(image, |(stem, _)| stem);
        stem.rsplit_once('_')
            .map_or(stem, |(person, _)| person)
            .to_string()
    };
    let faces: Vec<(String, &[f32])> = vectors
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(image, v)| (person(image), v.as_slice()))
        .collect();
    let mut sizes: HashMap<&str, usize> = HashMap::new();
    for (who, _) in &faces {
        *sizes.entry(who.as_str()).or_default() += 1;
    }
    let pairs = |n: usize| n * n.saturating_sub(1) / 2;
    let together: usize = sizes.values().map(|&n| pairs(n)).sum();
    let points: Vec<&[f32]> = faces.iter().map(|(_, v)| *v).collect();
    let mut line = String::from("  groups (neighbour: precision/recall)");
    for step in 4..=14 {
        let neighbour = step as f32 * 0.05;
        let settings = noflex_vision::cluster::Settings {
            join: neighbour,
            neighbour,
            min_points: 2,
            min_quality: 0.0,
        };
        let (mut joined, mut right) = (0, 0);
        for group in noflex_vision::cluster::dbscan(&points, &settings) {
            let mut members: HashMap<&str, usize> = HashMap::new();
            for &i in &group {
                *members.entry(faces[i].0.as_str()).or_default() += 1;
            }
            joined += pairs(group.len());
            right += members.values().map(|&n| pairs(n)).sum::<usize>();
        }
        write!(
            line,
            " {neighbour:.2}: {:.1}/{:.1}",
            100.0 * right as f32 / joined.max(1) as f32,
            100.0 * right as f32 / together.max(1) as f32,
        )
        .unwrap();
    }
    println!("{line}");
}
