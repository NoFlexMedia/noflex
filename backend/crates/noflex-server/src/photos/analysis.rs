// SPDX-License-Identifier: AGPL-3.0-only

//! Running Photos' models over every photo: SigLIP 2 for search, faces and
//! pets for people and pets, text, labels, places and a perceptual hash.
//!
//! Each model fills a slot and names the model in it; a photo is analysed in
//! a slot until the row in `photo_analysis` names that slot's current model,
//! so dropping in a new model reanalyses everything for it alone. A slot
//! whose files aren't in the assets directory is skipped until they are.
//! Newest uploads go first, one photo at a time, at the background gate.
//!
//! Previews are sealed like everything in a library, so the worker opens
//! them through [`Ingest`] as the byte routes do, and the pixels never touch
//! disk. A photo's admin-visible trace is a count: `serverActivity` never
//! names one.

use std::{
    collections::{HashMap, HashSet},
    io::Read as _,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use image::RgbImage;
use noflex_core::{LibraryId, PhotoDetectionId, WorkId};
use noflex_graphql::{AnalysisModel, PhotoAnalysisKind, PhotoAnalysisModels};
use noflex_photos::places::Gazetteer;
use noflex_plugin_host::{
    BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, Inference, PressureHandle,
};
use noflex_storage::{
    PhotoAsset, PhotoDerivativeKind,
    photo_intelligence::{
        AnalysisRecord, AnalysisSlot, DetectionKind, NewDetection, NormalizedBox, PLACES_SLOT,
        PlaceTag, SlotOutcome,
    },
    photo_saver::PhotoImageFormat,
};
use noflex_vision::{
    Runner, Tensor, VisionError, faces, labels, objects, ocr, pets, phash, siglip,
};

use super::{Ingest, PREVIEW_EDGE, derive::Pictures, people::People};

/// Photos taken from the queue at a time.
const BATCH: u32 = 16;
/// How often an idle worker looks for new photos; uploads land and get their
/// preview on their own schedule.
const IDLE_POLL: Duration = Duration::from_secs(20);
/// How long a photo whose model failed to run waits before it's tried again.
const RETRY_AFTER: Duration = Duration::from_secs(30 * 60);
/// How often the people and pets are regrouped while photos keep arriving;
/// otherwise whenever the queue drains.
const RECLUSTER_EVERY: Duration = Duration::from_secs(60 * 60);
/// Bumped when the label rules change, so photos are labelled again.
const LABEL_RULES: u32 = 1;
const PHASH_MODEL: &str = "phash-dct-1";

/// The asset files each slot runs, relative to the assets directory.
pub(crate) mod files {
    pub const SIGLIP: &str = "siglip2-base-p16-224/vision_model.onnx";
    pub const YUNET: &str = "yunet/face_detection_yunet_2023mar.onnx";
    pub const FACE: &str = "kprpe-vitb-dfa/kprpe-vitb-dfa.onnx";
    pub const RFDETR: &str = "rfdetr-nano/model.onnx";
    pub const PET: &str = "pet-recognition-small/model.onnx";
    pub const OCR_DETECT: &str = "pp-ocrv5-mobile-det/inference.onnx";
    pub const OCR_RECOGNIZE: &str = "pp-ocrv5-mobile-rec/inference.onnx";
    pub const OCR_DICTIONARY: &str = "pp-ocrv5-mobile-rec/inference.yml";
    pub const PLACES: &str = "geonames/places.tsv";
}

/// The namespace faces' vectors are stored under.
pub fn face_model() -> String {
    model_of(&[files::YUNET, files::FACE])
}

/// The namespace pets' vectors are stored under.
pub fn pet_model() -> String {
    model_of(&[files::RFDETR, files::PET])
}

/// The model in a slot is named by the pinned directories it runs from.
fn model_of(paths: &[&str]) -> String {
    paths
        .iter()
        .map(|path| path.split('/').next().unwrap_or(path))
        .collect::<Vec<_>>()
        .join("+")
}

/// [`Inference`] as `noflex-vision` runs models.
pub struct InferenceRunner(pub Arc<Inference>);

#[async_trait]
impl Runner for InferenceRunner {
    async fn run(
        &self,
        model: &Path,
        inputs: Vec<(String, Tensor)>,
    ) -> Result<HashMap<String, Tensor>, VisionError> {
        self.0
            .run(model, inputs)
            .await
            .map_err(|e| VisionError::Model(e.to_string()))
    }
}

/// The slots whose files are in place, with the gazetteer and OCR
/// dictionary they need, read once.
struct Slots {
    assets: PathBuf,
    semantic: Option<AnalysisSlot>,
    faces: Option<AnalysisSlot>,
    pets: Option<AnalysisSlot>,
    ocr: Option<AnalysisSlot>,
    labels: Option<AnalysisSlot>,
    places: Option<AnalysisSlot>,
    hash: AnalysisSlot,
}

impl Slots {
    fn all(&self) -> Vec<AnalysisSlot> {
        [
            &self.semantic,
            &self.faces,
            &self.pets,
            &self.ocr,
            &self.labels,
            &self.places,
        ]
        .into_iter()
        .flatten()
        .cloned()
        .chain([self.hash.clone()])
        .collect()
    }

    fn path(&self, file: &str) -> PathBuf {
        self.assets.join(file)
    }
}

/// The text recognizer's characters, and the gazetteer with the model name
/// its contents give it. Loaded on first use and kept.
#[derive(Default)]
struct Loaded {
    dictionary: OnceLock<Option<Arc<ocr::Dictionary>>>,
    gazetteer: OnceLock<Option<(String, Arc<Gazetteer>)>>,
}

/// The worker. See the module docs.
pub struct PhotoAnalysisWorker {
    ingest: Arc<Ingest>,
    pictures: Pictures,
    runner: Arc<InferenceRunner>,
    assets: Option<PathBuf>,
    pressure: PressureHandle,
    task: BackgroundTaskHandle,
    people: Arc<People>,
    loaded: Loaded,
    /// Photos whose model failed to run, and until when they wait.
    parked: std::sync::Mutex<HashMap<WorkId, Instant>>,
}

impl PhotoAnalysisWorker {
    /// `assets` is the directory `cargo xtask model-fetch` fills, the
    /// plugins' assets directory; without one nothing but hashes runs.
    /// `ffmpeg` decodes what the server can't in process, where no JPEG
    /// preview was kept.
    pub fn new(
        ingest: Arc<Ingest>,
        ffmpeg: PathBuf,
        inference: Arc<Inference>,
        assets: Option<PathBuf>,
        people: Arc<People>,
    ) -> Self {
        Self {
            pictures: Pictures::new(ingest.clone(), ffmpeg),
            ingest,
            runner: Arc::new(InferenceRunner(inference)),
            assets,
            pressure: PressureHandle::unmonitored(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoAnalysis),
            people,
            loaded: Loaded::default(),
            parked: std::sync::Mutex::default(),
        }
    }

    /// Hold photos back while the host is under pressure.
    pub fn with_pressure(mut self, pressure: PressureHandle) -> Self {
        self.pressure = pressure;
        self
    }

    /// Report progress through `task`.
    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    pub fn spawn(self: Arc<Self>) {
        tokio::spawn(async move {
            let mut last_recluster = Instant::now();
            loop {
                let (analysed, touched) = self.run_until_drained().await;
                if !touched.is_empty() || last_recluster.elapsed() >= RECLUSTER_EVERY {
                    self.people.recluster_all(&self.task).await;
                    last_recluster = Instant::now();
                }
                if analysed == 0 {
                    if let Err(error) = self.ingest.storage().prune_photo_vectors().await {
                        tracing::warn!(%error, "photos: pruning vectors failed");
                    }
                    tokio::time::sleep(IDLE_POLL).await;
                }
            }
        });
    }

    fn slots(&self) -> Slots {
        let assets = self.assets.clone().unwrap_or_default();
        let present = |paths: &[&str]| {
            self.assets.is_some() && paths.iter().all(|path| assets.join(path).is_file())
        };
        let slot = |name: &str, model: String| AnalysisSlot {
            slot: name.to_string(),
            model,
        };
        let ocr = present(&[
            files::OCR_DETECT,
            files::OCR_RECOGNIZE,
            files::OCR_DICTIONARY,
        ]);
        let places = self.gazetteer(&assets).map(|(model, _)| model);
        Slots {
            semantic: present(&[files::SIGLIP])
                .then(|| slot("semantic", model_of(&[files::SIGLIP]))),
            faces: present(&[files::YUNET, files::FACE]).then(|| slot("faces", face_model())),
            pets: present(&[files::RFDETR, files::PET]).then(|| slot("pets", pet_model())),
            ocr: ocr.then(|| slot("ocr", model_of(&[files::OCR_DETECT, files::OCR_RECOGNIZE]))),
            // Labels read the text too, for documents, so they're relabelled
            // when OCR comes or goes.
            labels: present(&[files::RFDETR]).then(|| {
                let mut model = model_of(&[files::RFDETR]);
                if ocr {
                    model.push_str("+ocr");
                }
                slot("labels", format!("{model}+rules-{LABEL_RULES}"))
            }),
            places: places.map(|model| slot(PLACES_SLOT, model)),
            hash: slot("hash", PHASH_MODEL.to_string()),
            assets,
        }
    }

    /// Each slot's model, or the files it's missing, for `photoAnalysis`.
    fn models(&self) -> Vec<AnalysisModel> {
        let slots = self.slots();
        let row = |kind, slot: &Option<AnalysisSlot>, needs: &[&str]| AnalysisModel {
            kind,
            model: slot.as_ref().map(|slot| slot.model.clone()),
            missing: match slot {
                Some(_) => Vec::new(),
                None => needs
                    .iter()
                    .filter(|path| self.assets.is_none() || !slots.path(path).is_file())
                    .map(|path| (*path).to_string())
                    .collect(),
            },
        };
        vec![
            row(
                PhotoAnalysisKind::Semantic,
                &slots.semantic,
                &[files::SIGLIP],
            ),
            row(
                PhotoAnalysisKind::Faces,
                &slots.faces,
                &[files::YUNET, files::FACE],
            ),
            row(
                PhotoAnalysisKind::Pets,
                &slots.pets,
                &[files::RFDETR, files::PET],
            ),
            row(
                PhotoAnalysisKind::Text,
                &slots.ocr,
                &[
                    files::OCR_DETECT,
                    files::OCR_RECOGNIZE,
                    files::OCR_DICTIONARY,
                ],
            ),
            row(PhotoAnalysisKind::Labels, &slots.labels, &[files::RFDETR]),
            row(PhotoAnalysisKind::Places, &slots.places, &[files::PLACES]),
            row(
                PhotoAnalysisKind::Duplicates,
                &Some(slots.hash.clone()),
                &[],
            ),
        ]
    }

    fn gazetteer(&self, assets: &Path) -> Option<(String, Arc<Gazetteer>)> {
        self.loaded
            .gazetteer
            .get_or_init(|| {
                let path = assets.join(files::PLACES);
                let text = std::fs::read_to_string(&path).ok()?;
                use sha2::Digest as _;
                let digest = sha2::Sha256::digest(text.as_bytes());
                let model = format!(
                    "geonames-{}",
                    digest[..6]
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                );
                let gazetteer = Gazetteer::parse(&text);
                tracing::info!(places = gazetteer.len(), "photos: gazetteer loaded");
                Some((model, Arc::new(gazetteer)))
            })
            .clone()
    }

    fn dictionary(&self, slots: &Slots) -> Option<Arc<ocr::Dictionary>> {
        self.loaded
            .dictionary
            .get_or_init(|| {
                let text = std::fs::read_to_string(slots.path(files::OCR_DICTIONARY)).ok()?;
                ocr::Dictionary::from_inference_yml(&text).map(Arc::new)
            })
            .clone()
    }

    fn parked(&self, work: WorkId) -> bool {
        let mut parked = self.parked.lock().unwrap_or_else(|e| e.into_inner());
        parked.retain(|_, until| *until > Instant::now());
        parked.contains_key(&work)
    }

    fn park(&self, work: WorkId) {
        self.parked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(work, Instant::now() + RETRY_AFTER);
    }

    /// Analyse until nothing is left, returning how many photos were and the
    /// libraries whose faces or pets changed.
    async fn run_until_drained(&self) -> (usize, HashSet<LibraryId>) {
        let slots = self.slots();
        let wanted = slots.all();
        let storage = self.ingest.storage().clone();
        let mut gate = self.pressure.gate();
        let mut touched = HashSet::new();
        let mut analysed = 0;
        let mut run = None;
        // Each batch is read from past the last, so a batch of photos put off
        // after failing doesn't hide the older ones behind it.
        let mut after = None;
        loop {
            let pending = match storage.photo_analysis_pending(&wanted, BATCH, after).await {
                Ok(pending) => pending,
                Err(error) => {
                    tracing::warn!(%error, "photos: listing what to analyse failed");
                    break;
                }
            };
            let Some(last) = pending.last() else {
                break;
            };
            after = Some(last.asset.work_id);
            let pending: Vec<_> = pending
                .into_iter()
                .filter(|item| !self.parked(item.asset.work_id))
                .collect();
            if pending.is_empty() {
                continue;
            }
            let guard = run.get_or_insert_with(|| {
                let guard = self.task.start();
                guard.step(BackgroundStep::AnalysingPhotos, None);
                guard
            });
            for item in pending {
                guard.admit(&mut gate).await;
                let started = Instant::now();
                let outcome = self.analyse(&slots, &item.asset, &item.slots).await;
                let ok = match outcome {
                    Ok(record) => {
                        let people = record.faces.as_ref().is_some_and(|(_, f)| !f.is_empty())
                            || record.pets.as_ref().is_some_and(|(_, p)| !p.is_empty());
                        match storage.record_photo_analysis(&record).await {
                            Ok(()) => {
                                if people {
                                    touched.insert(item.asset.library_id);
                                }
                                tracing::debug!(
                                    slots = ?item.slots,
                                    elapsed_ms = started.elapsed().as_millis() as u64,
                                    "photos: analysed"
                                );
                                true
                            }
                            Err(error) => {
                                tracing::warn!(work = %item.asset.work_id, %error, "photos: recording analysis failed");
                                self.park(item.asset.work_id);
                                false
                            }
                        }
                    }
                    Err(error) => {
                        tracing::warn!(work = %item.asset.work_id, %error, "photos: a model couldn't run");
                        self.park(item.asset.work_id);
                        false
                    }
                };
                guard.finished(ok);
                analysed += 1;
            }
            // New faces and pets join who they look like at once; finding
            // new people waits for the queue to drain.
            for library in &touched {
                self.people.assign_new(*library).await;
            }
        }
        (analysed, touched)
    }

    /// The picture every slot reads, upright and no larger than a preview,
    /// as taken rather than as edited (an edit can crop a face away, and is
    /// undone at will): the plain JPEG preview where one was kept, else the
    /// photo decoded as its pictures are made, AVIF included. Locked photos
    /// are never read.
    async fn preview(&self, asset: &PhotoAsset) -> Result<Option<RgbImage>, String> {
        if asset.locked {
            return Ok(None);
        }
        let Some(key) = self
            .ingest
            .work_key(asset)
            .await
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let kept = self
            .ingest
            .storage()
            .photo_derivative(
                asset.work_id,
                PhotoDerivativeKind::Preview,
                PhotoImageFormat::Jpeg,
            )
            .await
            .map_err(|e| e.to_string())?;
        let picture = match kept {
            Some(kept) => {
                let file_id = super::ingest::derivative_file_id(
                    asset.work_id,
                    PhotoDerivativeKind::Preview,
                    PhotoImageFormat::Jpeg,
                );
                let reader = self
                    .ingest
                    .open_sealed(&key, kept.path.into(), file_id)
                    .await
                    .map_err(|e| e.to_string())?;
                tokio::task::spawn_blocking(move || {
                    let mut reader = reader;
                    let mut bytes = Vec::new();
                    reader.read_to_end(&mut bytes).ok()?;
                    image::load_from_memory(&bytes).ok()
                })
                .await
                .map_err(|e| e.to_string())?
            }
            None => Some(
                self.pictures
                    .upright(asset, &key)
                    .await
                    .map_err(|e| e.to_string())?,
            ),
        };
        Ok(picture.map(|picture| {
            if picture.width().max(picture.height()) > PREVIEW_EDGE {
                picture.resize(
                    PREVIEW_EDGE,
                    PREVIEW_EDGE,
                    image::imageops::FilterType::Triangle,
                )
            } else {
                picture
            }
            .to_rgb8()
        }))
    }

    /// Everything the pending `wanted` slots find in one photo. A model that
    /// couldn't run fails the whole photo, which is tried again later; one
    /// that ran and can't read it marks its slot failed.
    async fn analyse(
        &self,
        slots: &Slots,
        asset: &PhotoAsset,
        wanted: &[String],
    ) -> Result<AnalysisRecord, VisionError> {
        let wants = |slot: &Option<AnalysisSlot>| {
            slot.as_ref()
                .filter(|slot| wanted.contains(&slot.slot))
                .cloned()
        };
        let mut record = AnalysisRecord {
            work_id: asset.work_id,
            ..AnalysisRecord::default()
        };
        if let Some(slot) = wants(&slots.places) {
            record.places = Some(self.places(asset, &slots.assets));
            record.located = asset.location;
            record.slots.push((slot, SlotOutcome::Analysed));
        }
        let pixel_slots = [
            wants(&slots.semantic),
            wants(&slots.faces),
            wants(&slots.pets),
            wants(&slots.ocr),
            wants(&slots.labels),
            wanted
                .contains(&slots.hash.slot)
                .then(|| slots.hash.clone()),
        ];
        if pixel_slots.iter().all(Option::is_none) {
            return Ok(record);
        }
        let picture = match self.preview(asset).await {
            Ok(Some(picture)) => picture,
            unreadable => {
                tracing::info!(work = %asset.work_id, error = ?unreadable.err(), "photos: preview unreadable");
                // No preview, or one that won't decode: nothing pixel-based
                // can read it until the model changes.
                record.slots.extend(
                    pixel_slots
                        .into_iter()
                        .flatten()
                        .map(|slot| (slot, SlotOutcome::Failed)),
                );
                return Ok(record);
            }
        };
        let runner = self.runner.as_ref();
        if let Some(slot) = wants(&slots.semantic) {
            let vector = siglip::embed(runner, &slots.path(files::SIGLIP), &picture).await?;
            record.semantic = Some((slot.clone(), vector));
            record.slots.push((slot, SlotOutcome::Analysed));
        }
        if let Some(slot) = wants(&slots.faces) {
            let faces = self.faces(slots, &picture).await?;
            record.faces = Some((slot.clone(), faces));
            record.slots.push((slot, SlotOutcome::Analysed));
        }
        let want_labels = wants(&slots.labels);
        let want_pets = wants(&slots.pets);
        let things = if want_labels.is_some() || want_pets.is_some() {
            objects::detect(runner, &slots.path(files::RFDETR), &picture).await?
        } else {
            Vec::new()
        };
        if let Some(slot) = want_pets {
            let mut found = Vec::new();
            for animal in things.iter().filter(|thing| thing.is_pet()) {
                let vector = pets::embed(runner, &slots.path(files::PET), &picture, animal).await?;
                found.push(NewDetection {
                    id: PhotoDetectionId::new(),
                    kind: DetectionKind::Pet,
                    bbox: NormalizedBox {
                        x: animal.x,
                        y: animal.y,
                        width: animal.width,
                        height: animal.height,
                    },
                    landmarks: Vec::new(),
                    score: animal.score,
                    quality: pets::quality(animal, &picture),
                    label: Some(animal.label.to_string()),
                    vector,
                });
            }
            record.pets = Some((slot.clone(), found));
            record.slots.push((slot, SlotOutcome::Analysed));
        }
        let want_ocr = wants(&slots.ocr);
        let dictionary = (want_ocr.is_some() || want_labels.is_some())
            .then(|| slots.ocr.as_ref().and_then(|_| self.dictionary(slots)))
            .flatten();
        let text = match dictionary {
            Some(dictionary) => Some(
                ocr::read(
                    runner,
                    &slots.path(files::OCR_DETECT),
                    &slots.path(files::OCR_RECOGNIZE),
                    &dictionary,
                    &picture,
                )
                .await?,
            ),
            None => None,
        };
        if let Some(slot) = want_ocr {
            record.text = Some(text.clone().unwrap_or_default());
            record.slots.push((slot, SlotOutcome::Analysed));
        }
        if let Some(slot) = want_labels {
            let title = self.title(asset).await;
            let facts = labels::Facts {
                camera: asset.camera_make.is_some() || asset.camera_model.is_some(),
                lens: asset.lens.as_deref(),
                file_name: title.as_deref(),
                text_chars: text.as_ref().map_or(0, |t| t.chars().count()),
            };
            record.labels = Some(labels::labels(facts, &things));
            record.slots.push((slot, SlotOutcome::Analysed));
        }
        if wanted.contains(&slots.hash.slot) {
            let picture = picture.clone();
            record.phash = tokio::task::spawn_blocking(move || phash::phash(&picture))
                .await
                .ok();
            record
                .slots
                .push((slots.hash.clone(), SlotOutcome::Analysed));
        }
        Ok(record)
    }

    /// A photo's file name, which is its work's title.
    async fn title(&self, asset: &PhotoAsset) -> Option<String> {
        self.ingest
            .storage()
            .get_work(asset.work_id)
            .await
            .ok()
            .flatten()
            .map(|work| work.title)
    }

    async fn faces(
        &self,
        slots: &Slots,
        picture: &RgbImage,
    ) -> Result<Vec<NewDetection>, VisionError> {
        let runner = self.runner.as_ref();
        let found = faces::detect(runner, &slots.path(files::YUNET), picture).await?;
        let (width, height) = (picture.width() as f32, picture.height() as f32);
        let mut out = Vec::new();
        for face in found.iter().filter(|face| face.embeddable()) {
            let aligned = faces::align(picture, face);
            let vector = faces::embed(runner, &slots.path(files::FACE), &aligned).await?;
            out.push(NewDetection {
                id: PhotoDetectionId::new(),
                kind: DetectionKind::Face,
                bbox: NormalizedBox {
                    x: (face.x / width).clamp(0.0, 1.0),
                    y: (face.y / height).clamp(0.0, 1.0),
                    width: (face.width / width).clamp(0.0, 1.0),
                    height: (face.height / height).clamp(0.0, 1.0),
                },
                landmarks: face
                    .landmarks
                    .iter()
                    .map(|[x, y]| [x / width, y / height])
                    .collect(),
                score: face.score,
                quality: face.quality(),
                label: None,
                vector,
            });
        }
        Ok(out)
    }

    fn places(&self, asset: &PhotoAsset, assets: &Path) -> Vec<PlaceTag> {
        let Some((_, gazetteer)) = self.gazetteer(assets) else {
            return Vec::new();
        };
        let Some(location) = asset.location else {
            return Vec::new();
        };
        let Some(found) = gazetteer.locate(location.latitude, location.longitude) else {
            return Vec::new();
        };
        [Some(found.country), found.region, found.city]
            .into_iter()
            .flatten()
            .map(|named| PlaceTag {
                slug: named.key,
                display: named.name,
            })
            .collect()
    }
}

impl PhotoAnalysisModels for PhotoAnalysisWorker {
    fn models(&self) -> Vec<AnalysisModel> {
        PhotoAnalysisWorker::models(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slots_model_is_named_by_its_pinned_dirs() {
        assert_eq!(model_of(&[files::SIGLIP]), "siglip2-base-p16-224");
        assert_eq!(
            model_of(&[files::YUNET, files::FACE]),
            "yunet+kprpe-vitb-dfa"
        );
    }
}
