// SPDX-License-Identifier: AGPL-3.0-only

//! Rendering a photo's edit as its Edited edition, and serving what that
//! made.
//!
//! An edit is a recipe ([`PhotoEditRecipe`]); the original is never
//! touched. Saving one wakes [`EditRenderer`], which reads the original (or
//! its optimized copy once the original is discarded), applies the recipe
//! full size, and keeps the result sealed as the work's one Edited media
//! file, with a thumbnail and preview in AVIF and JPEG and a ThumbHash made
//! from it as the deriver makes them for originals. Each render's files
//! have names of their own beside the work's other made files, so a newer
//! render never writes over the one shown; what a revert or a newer render
//! leaves is queued in `photo_file_removals` by the store.
//!
//! A locked photo's edit is rendered under its Locked Folder's key, only
//! while that folder is open.
//!
//! # The math
//!
//! The web editor draws the same recipe live (`web/src/lib/photos/edit/`),
//! so both follow these formulas exactly; change them together. Values are
//! floats, colours in 0–1.
//!
//! **Geometry.** The source is the original upright (EXIF orientation
//! applied), `W × H`. Quarter turns `k = rotate` make the turned frame
//! `W' × H'` (`H × W` when `k` is odd). The output is
//! `round(crop.width · W') × round(crop.height · H')`, at least 1 a side,
//! and each output pixel `(i, j)` is sampled as follows:
//!
//! 1. `u = (i + ½) / Wo`, `v = (j + ½) / Ho`.
//! 2. `p = ((crop.x + u · crop.width) · W', (crop.y + v · crop.height) · H')`.
//! 3. Undo the straighten, `θ = straighten` in degrees clockwise, about the
//!    centre `c = (W'/2, H'/2)`: with `d = p − c`,
//!    `q = (c.x + cos θ · d.x + sin θ · d.y, c.y − sin θ · d.x + cos θ · d.y)`.
//! 4. `s = q.x / W'`, `t = q.y / H'`; a horizontal flip makes `s = 1 − s`, a
//!    vertical one `t = 1 − t`.
//! 5. Undo the turns to the source's `(a, b)`: `k = 0` → `(s, t)`, `1` →
//!    `(t, 1 − s)`, `2` → `(1 − s, 1 − t)`, `3` → `(1 − t, s)`.
//! 6. Sample bilinearly at pixel `(a · W − ½, b · H − ½)`, clamping to the
//!    edge (a GPU's `LINEAR` + `CLAMP_TO_EDGE`).
//!
//! **Colour**, per pixel on the sampled sRGB value `x`, each adjustment from
//! -1 to 1:
//!
//! 1. To linear light: `l = x / 12.92` when `x ≤ 0.04045`, else
//!    `((x + 0.055) / 1.055)^2.4`.
//! 2. Exposure: `l ·= 2^(2 · exposure)`.
//! 3. White balance: `r ·= 2^(0.25 · warmth + 0.125 · tint)`,
//!    `g ·= 2^(−0.25 · tint)`, `b ·= 2^(−0.25 · warmth + 0.125 · tint)`.
//! 4. Back to sRGB, clamped: `x = 12.92 · l` when `l ≤ 0.0031308`, else
//!    `1.055 · l^(1/2.4) − 0.055`, with `l` clamped to 0–1 first.
//! 5. Shadows and highlights, per channel:
//!    `x += 0.9 · shadows · x · (1 − x)² + 0.9 · highlights · x² · (1 − x)`.
//! 6. Contrast: `x = (x − ½) · (1 + 0.75 · contrast) + ½`.
//! 7. Saturation, about luma `y = 0.2126 r + 0.7152 g + 0.0722 b`:
//!    `x = y + (x − y) · (1 + saturation)`.
//! 8. Vignette, by distance from the output's centre with the corners at 1:
//!    `dx = 2u − 1`, `dy = 2v − 1`, `α = Wo / Ho`,
//!    `ρ = √((dx² α² + dy²) / (α² + 1))`,
//!    `x ·= 1 − 0.6 · vignette · smoothstep(0.3, 1, ρ)`.
//! 9. Clamp to 0–1 and round to 8 bits.
//!
//! Filters are presets of the adjustments, kept by the clients; the recipe
//! carries the values they set, so a filter is drawn by these formulas too.

use std::{path::PathBuf, sync::Arc, time::Duration};

use axum::http::StatusCode;
use image::{DynamicImage, RgbImage};
use noflex_core::{EditionId, MediaFileId, WorkId};
use noflex_plugin_host::{
    BackgroundGate, BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle,
    RunGuard, pressure::Resource,
};
use noflex_storage::{
    EditRender, Edition, MediaFile, PhotoAdjustments, PhotoAsset, PhotoCrop, PhotoDerivative,
    PhotoDerivativeKind, PhotoEdit, PhotoEditRecipe, PhotoFileOrigin, PhotoFileRole,
    PhotoImageFormat,
};
use time::OffsetDateTime;
use tokio::sync::mpsc::UnboundedReceiver;

use super::{
    derive::{self, DeriveError, Pictures},
    files::{FileKey, Reader},
    ingest::{Ingest, derivative_file_id, media_file_id},
    routes::PhotoRouteState,
    still::Still,
};

/// The largest edited picture ffmpeg's decode is asked for, a side. What the
/// image crate reads is edited at full size.
const MAX_EDGE: u32 = 8192;
/// The edited picture's JPEG quality: a picture people keep, not a preview.
const FULL_QUALITY: u8 = 92;
/// Edits taken from the queue at a time.
const BATCH: u32 = 4;

/// Renders edits as they're saved, woken through `PhotoEditWake` and
/// looking again every ten minutes.
pub struct EditRenderer {
    ingest: Arc<Ingest>,
    pictures: Pictures,
    wake: UnboundedReceiver<WorkId>,
    pressure: PressureHandle,
    task: BackgroundTaskHandle,
    events: Option<Arc<noflex_graphql::PhotoEventsBus>>,
}

impl EditRenderer {
    pub fn new(ingest: Arc<Ingest>, wake: UnboundedReceiver<WorkId>) -> Self {
        Self {
            pictures: Pictures::new(ingest.clone(), ingest.ffmpeg().to_path_buf()),
            ingest,
            wake,
            pressure: PressureHandle::unmonitored(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoEdits),
            events: None,
        }
    }

    /// Hold back between edits while the host is under pressure.
    pub fn with_pressure(mut self, pressure: PressureHandle) -> Self {
        self.pressure = pressure;
        self
    }

    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    pub fn with_events(mut self, events: Arc<noflex_graphql::PhotoEventsBus>) -> Self {
        self.events = Some(events);
        self
    }

    pub fn spawn(mut self) {
        tokio::spawn(async move {
            let mut gate = self.pressure.gate(&[Resource::Cpu, Resource::Disk]);
            loop {
                let run = self.task.start();
                while self.run_with(Some((&run, &mut gate))).await > 0 {}
                drop(run);
                let woken = tokio::time::timeout(Duration::from_secs(600), self.wake.recv()).await;
                if let Ok(None) = woken {
                    // Nothing saves edits any more; keep the ten-minute round.
                    tokio::time::sleep(Duration::from_secs(600)).await;
                }
                while self.wake.try_recv().is_ok() {}
            }
        });
    }

    /// Render one batch, returning how many edits it settled.
    pub async fn run_once(&self) -> usize {
        self.run_with(None).await
    }

    async fn run_with(&self, mut gated: Option<(&RunGuard<'_>, &mut BackgroundGate)>) -> usize {
        let storage = self.ingest.storage().clone();
        let mut batch = Vec::new();
        match storage.photo_edits_to_render(BATCH, None).await {
            Ok(edits) => batch.extend(edits),
            Err(error) => tracing::warn!(%error, "photos: listing edits to render failed"),
        }
        // A locked photo's edit is sealed under its folder's key, which is
        // only to hand while its owner has the folder open.
        for library in self.ingest.unlocks().libraries() {
            match storage.photo_edits_to_render(BATCH, Some(library)).await {
                Ok(edits) => batch.extend(edits),
                Err(error) => tracing::warn!(%error, "photos: listing locked edits failed"),
            }
        }
        if batch.is_empty() {
            return 0;
        }
        if let Some((run, _)) = gated.as_ref() {
            run.step(BackgroundStep::PhotoEditing, None);
        }
        let mut settled = 0;
        for edit in batch {
            if let Some((run, gate)) = gated.as_mut() {
                run.admit(gate).await;
            }
            let ok = self.settle(&edit).await;
            settled += usize::from(ok);
            if let Some((run, _)) = gated.as_ref() {
                run.finished(ok);
            }
        }
        settled
    }

    /// Render and record `edit`, returning whether it's settled.
    async fn settle(&self, edit: &PhotoEdit) -> bool {
        let storage = self.ingest.storage();
        let asset = match storage.get_photo_asset(edit.work_id).await {
            Ok(Some(asset)) => asset,
            Ok(None) => return false,
            Err(error) => {
                tracing::warn!(work = %edit.work_id, %error, "photos: reading an edited photo failed");
                return false;
            }
        };
        let key = match self.ingest.work_key(&asset).await {
            Ok(Some(key)) => key,
            // Its Locked Folder shut meanwhile.
            Ok(None) => return false,
            Err(error) => {
                tracing::warn!(work = %edit.work_id, %error, "photos: no key for an edit");
                return false;
            }
        };
        let render = match self.render(edit, &asset, &key).await {
            Ok(render) => render,
            Err(DeriveError::Unreadable(why)) => {
                tracing::info!(work = %edit.work_id, %why, "photos: an edited photo couldn't be read");
                EditRender::Unreadable
            }
            Err(DeriveError::Ingest(error)) => {
                tracing::warn!(work = %edit.work_id, %error, "photos: rendering an edit failed");
                return false;
            }
        };
        match storage
            .record_photo_edit_render(edit.work_id, edit.revision, key.sealed_under(), &render)
            .await
        {
            Ok(true) => {
                if let Some(events) = &self.events
                    && let Ok(Some(asset)) = storage.get_photo_asset(edit.work_id).await
                {
                    events.emit_library(noflex_graphql::PhotoLibraryUpdate {
                        library_id: asset.library_id,
                        kind: noflex_graphql::PhotoLibraryUpdateKind::EditSettled,
                        work_id: asset.work_id,
                        month: Some(asset.taken_month),
                    });
                }
                true
            }
            Ok(false) => {
                // Saved again, reverted or moved meanwhile: nothing refers to
                // what was made.
                if let EditRender::Made {
                    media_file,
                    derivatives,
                    ..
                } = &render
                {
                    let paths = derivatives
                        .iter()
                        .map(|d| &d.path)
                        .chain([&media_file.path]);
                    for path in paths {
                        let _ = tokio::fs::remove_file(path).await;
                    }
                }
                true
            }
            Err(error) => {
                tracing::warn!(work = %edit.work_id, %error, "photos: recording an edit failed");
                false
            }
        }
    }

    async fn render(
        &self,
        edit: &PhotoEdit,
        asset: &PhotoAsset,
        key: &FileKey,
    ) -> Result<EditRender, DeriveError> {
        let files = self.ingest.storage().photo_files(asset.work_id).await?;
        let primary = |origin| {
            files
                .iter()
                .find(|f| f.role == PhotoFileRole::Primary && f.origin == origin)
        };
        // The original while it's kept, else the copy kept in its place.
        let source = primary(PhotoFileOrigin::Upload)
            .or_else(|| primary(PhotoFileOrigin::Optimized))
            .ok_or_else(|| DeriveError::Unreadable("no file to edit".into()))?;
        let still = Still::open(&self.ingest, key, source).await?;
        // The copy kept in the original's place carries its EXIF too.
        let embedded = still
            .read_with(|source| noflex_photos::Embedded::read_from(source))
            .await?;
        let stored = asset.width.zip(asset.height);
        let picture = derive::decode(self.ingest.ffmpeg(), &still, stored, MAX_EDGE).await?;
        let recipe = edit.recipe.clone();
        let (full, made, width, height) = tokio::task::spawn_blocking(move || {
            let edited = apply(&recipe, &picture.to_rgb8());
            drop(picture);
            let (width, height) = edited.dimensions();
            let full = noflex_core::jpeg::encode_rgb(edited.as_raw(), width, height, FULL_QUALITY)
                .map_err(|e| DeriveError::Unreadable(format!("encoding: {e}")))?;
            // When, where and with what it was taken, upright as its pixels
            // now are. Only the full picture: its thumbnails go to public
            // links, which never show a place.
            let full = embedded.exif_into_jpeg(&full);
            let made = derive::render(DynamicImage::ImageRgb8(edited));
            Ok::<_, DeriveError>((full, made, width, height))
        })
        .await
        .map_err(|e| DeriveError::Ingest(std::io::Error::other(e).into()))??;

        let id = MediaFileId::new();
        let path = self.made_path(asset, key, &format!("edited-{id}.jpg"));
        let size_bytes = full.len() as u64;
        self.ingest
            .store(key, path.clone(), media_file_id(id), full)
            .await?;
        let mut derivatives = Vec::with_capacity(4);
        for (kind, picture) in [
            (PhotoDerivativeKind::EditedThumb, Arc::new(made.thumb)),
            (PhotoDerivativeKind::EditedPreview, Arc::new(made.preview)),
        ] {
            for format in [PhotoImageFormat::Jpeg, PhotoImageFormat::Avif] {
                let bytes = match self.pictures.encode(picture.clone(), kind, format).await {
                    Ok(bytes) => bytes,
                    // A JPEG is enough to show; AVIF is made when ffmpeg can.
                    Err(DeriveError::Unreadable(why)) if format == PhotoImageFormat::Avif => {
                        tracing::debug!(work = %asset.work_id, %why, "photos: no AVIF of an edit");
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                let name = match kind.base() {
                    PhotoDerivativeKind::Thumb => "thumb",
                    _ => "preview",
                };
                let made_at = self.made_path(
                    asset,
                    key,
                    &format!("edited-{id}-{name}.{}", format.extension()),
                );
                let size_bytes = bytes.len() as u64;
                self.ingest
                    .store(
                        key,
                        made_at.clone(),
                        derivative_file_id(asset.work_id, kind, format),
                        bytes,
                    )
                    .await?;
                derivatives.push(PhotoDerivative {
                    work_id: asset.work_id,
                    kind,
                    format,
                    path: made_at.to_string_lossy().into_owned(),
                    width: picture.width(),
                    height: picture.height(),
                    size_bytes,
                });
            }
        }
        let edition = Edition {
            chapters_source: Default::default(),
            id: EditionId::new(),
            work_id: asset.work_id,
            name: "Edited".to_string(),
            runtime_ms: None,
            chapters: Vec::new(),
        };
        let media_file = MediaFile {
            id,
            edition_id: edition.id,
            path: path.to_string_lossy().into_owned(),
            part_index: 0,
            size_bytes,
            mtime: OffsetDateTime::now_utc(),
            container: Some("jpg".to_string()),
            probe: serde_json::json!({}).into(),
            subtitle_tracks: Vec::new(),
        };
        Ok(EditRender::Made {
            edition,
            media_file,
            derivatives,
            width,
            height,
            thumbhash: made.thumbhash,
        })
    }

    /// Where a file of `asset`'s edit is kept: among what's made from its
    /// work, as `key` writes it.
    fn made_path(&self, asset: &PhotoAsset, key: &FileKey, tag: &str) -> PathBuf {
        self.ingest
            .made_path(asset.library_id, asset.work_id, tag, key.writes())
    }
}

/// The picture `asset`'s edit made, opened with `key`, while `rendition` is
/// the one shown: `None` the full-size JPEG, else a thumbnail or preview of
/// it, AVIF when `avif` and one is made. Returns it opened, with its type.
pub(super) async fn open_edited(
    state: &PhotoRouteState,
    asset: &PhotoAsset,
    key: &FileKey,
    rendition: MediaFileId,
    kind: Option<PhotoDerivativeKind>,
    avif: bool,
) -> Result<(Reader, &'static str, String), StatusCode> {
    let internal = |error: noflex_storage::StorageError| {
        tracing::error!(%error, "photos: reading an edit failed");
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let shown = asset
        .edit
        .as_ref()
        .and_then(|edit| edit.rendition.as_ref())
        .map(|r| r.media_file_id);
    if shown != Some(rendition) {
        return Err(StatusCode::NOT_FOUND);
    }
    let (path, file_id, mime) = match kind {
        None => {
            let media = state
                .storage
                .media_file_by_id(rendition)
                .await
                .map_err(internal)?
                .ok_or(StatusCode::NOT_FOUND)?;
            (media.path, media_file_id(rendition), "image/jpeg")
        }
        Some(kind) => {
            let formats: &[PhotoImageFormat] = if avif {
                &[PhotoImageFormat::Avif, PhotoImageFormat::Jpeg]
            } else {
                &[PhotoImageFormat::Jpeg]
            };
            let mut found = None;
            for format in formats {
                if let Some(made) = state
                    .storage
                    .photo_derivative(asset.work_id, kind, *format)
                    .await
                    .map_err(internal)?
                {
                    found = Some(made);
                    break;
                }
            }
            let made = found.ok_or(StatusCode::NOT_FOUND)?;
            (
                made.path,
                derivative_file_id(asset.work_id, kind, made.format),
                made.format.mime(),
            )
        }
    };
    let reader = state
        .ingest
        .open_at(key, PathBuf::from(&path), file_id)
        .await
        .map_err(|error| {
            tracing::error!(work = %asset.work_id, %error, "photos: opening an edit's file failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    Ok((reader, mime, path))
}

/// `recipe` applied to `source`, the original upright, by the formulas in
/// the module's documentation.
pub fn apply(recipe: &PhotoEditRecipe, source: &RgbImage) -> RgbImage {
    let (w, h) = (source.width() as f32, source.height() as f32);
    let turns = recipe.rotate % 4;
    let (tw, th) = if turns % 2 == 1 { (h, w) } else { (w, h) };
    let crop = recipe.crop.unwrap_or(PhotoCrop::FULL);
    let out_w = ((crop.width as f32 * tw).round() as u32).max(1);
    let out_h = ((crop.height as f32 * th).round() as u32).max(1);
    let theta = (recipe.straighten as f32).to_radians();
    let (sin, cos) = theta.sin_cos();
    let tone = Tone::new(&recipe.adjustments, out_w as f32 / out_h as f32);
    let geometry = Geometry {
        crop: [
            crop.x as f32,
            crop.y as f32,
            crop.width as f32,
            crop.height as f32,
        ],
        turned: (tw, th),
        sin,
        cos,
        turns,
        flip: (recipe.flip_horizontal, recipe.flip_vertical),
    };

    let mut out = RgbImage::new(out_w, out_h);
    let row_bytes = out_w as usize * 3;
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(8);
    let rows_each = (out_h as usize).div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (chunk_index, chunk) in out.chunks_mut(rows_each * row_bytes).enumerate() {
            let (geometry, tone) = (&geometry, &tone);
            scope.spawn(move || {
                for (row_in_chunk, row) in chunk.chunks_mut(row_bytes).enumerate() {
                    let j = chunk_index * rows_each + row_in_chunk;
                    let v = (j as f32 + 0.5) / out_h as f32;
                    for (i, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                        let u = (i as f32 + 0.5) / out_w as f32;
                        let (a, b) = geometry.source(u, v);
                        let colour = tone.apply(sample(source, a * w - 0.5, b * h - 0.5), u, v);
                        for (byte, value) in pixel.iter_mut().zip(colour) {
                            *byte = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                        }
                    }
                }
            });
        }
    });
    out
}

/// Steps 2 to 5 of the geometry.
struct Geometry {
    crop: [f32; 4],
    turned: (f32, f32),
    sin: f32,
    cos: f32,
    turns: u8,
    flip: (bool, bool),
}

impl Geometry {
    /// The source's normalized point output point `(u, v)` shows.
    fn source(&self, u: f32, v: f32) -> (f32, f32) {
        let (tw, th) = self.turned;
        let [x, y, width, height] = self.crop;
        let p = ((x + u * width) * tw, (y + v * height) * th);
        let (dx, dy) = (p.0 - tw / 2.0, p.1 - th / 2.0);
        let q = (
            tw / 2.0 + self.cos * dx + self.sin * dy,
            th / 2.0 - self.sin * dx + self.cos * dy,
        );
        let (mut s, mut t) = (q.0 / tw, q.1 / th);
        if self.flip.0 {
            s = 1.0 - s;
        }
        if self.flip.1 {
            t = 1.0 - t;
        }
        match self.turns {
            1 => (t, 1.0 - s),
            2 => (1.0 - s, 1.0 - t),
            3 => (1.0 - t, s),
            _ => (s, t),
        }
    }
}

/// Bilinear at pixel position `(x, y)`, clamped to the edge, in 0–1.
fn sample(source: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let max_x = source.width() as i64 - 1;
    let max_y = source.height() as i64 - 1;
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let at = |x: i64, y: i64| {
        source
            .get_pixel(x.clamp(0, max_x) as u32, y.clamp(0, max_y) as u32)
            .0
    };
    let (x0, y0) = (x0 as i64, y0 as i64);
    let (p00, p10, p01, p11) = (
        at(x0, y0),
        at(x0 + 1, y0),
        at(x0, y0 + 1),
        at(x0 + 1, y0 + 1),
    );
    std::array::from_fn(|c| {
        let top = f32::from(p00[c]) * (1.0 - fx) + f32::from(p10[c]) * fx;
        let bottom = f32::from(p01[c]) * (1.0 - fx) + f32::from(p11[c]) * fx;
        (top * (1.0 - fy) + bottom * fy) / 255.0
    })
}

/// The colour steps, with what each adjustment works out to.
struct Tone {
    adjust: PhotoAdjustments,
    gains: [f32; 3],
    aspect: f32,
}

const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

impl Tone {
    fn new(adjust: &PhotoAdjustments, aspect: f32) -> Self {
        let exposure = (2.0 * adjust.exposure as f32).exp2();
        let (warmth, tint) = (adjust.warmth as f32, adjust.tint as f32);
        Self {
            adjust: *adjust,
            gains: [
                exposure * (0.25 * warmth + 0.125 * tint).exp2(),
                exposure * (-0.25 * tint).exp2(),
                exposure * (-0.25 * warmth + 0.125 * tint).exp2(),
            ],
            aspect,
        }
    }

    fn apply(&self, colour: [f32; 3], u: f32, v: f32) -> [f32; 3] {
        let a = &self.adjust;
        let (shadows, highlights) = (a.shadows as f32, a.highlights as f32);
        let contrast = 1.0 + 0.75 * a.contrast as f32;
        let mut x: [f32; 3] = std::array::from_fn(|c| {
            let x = encode((decode(colour[c]) * self.gains[c]).clamp(0.0, 1.0));
            let x = x
                + 0.9 * shadows * x * (1.0 - x) * (1.0 - x)
                + 0.9 * highlights * x * x * (1.0 - x);
            (x - 0.5) * contrast + 0.5
        });
        let luma: f32 = x.iter().zip(LUMA).map(|(x, w)| x * w).sum();
        let saturation = 1.0 + a.saturation as f32;
        for value in &mut x {
            *value = luma + (*value - luma) * saturation;
        }
        if a.vignette != 0.0 {
            let (dx, dy) = (2.0 * u - 1.0, 2.0 * v - 1.0);
            let aspect = self.aspect * self.aspect;
            let rho = ((dx * dx * aspect + dy * dy) / (aspect + 1.0)).sqrt();
            let factor = 1.0 - 0.6 * a.vignette as f32 * smoothstep(0.3, 1.0, rho);
            for value in &mut x {
                *value *= factor;
            }
        }
        x
    }
}

fn decode(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(l: f32) -> f32 {
    if l <= 0.003_130_8 {
        12.92 * l
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use noflex_storage::{PhotoAdjustments, PhotoCrop};

    use super::*;

    /// A picture whose every pixel says where it is: red across, green down.
    fn gradient(width: u32, height: u32) -> RgbImage {
        RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([
                (x * 255 / (width - 1)) as u8,
                (y * 255 / (height - 1)) as u8,
                96,
            ])
        })
    }

    #[test]
    fn an_empty_recipe_keeps_every_pixel() {
        let source = gradient(40, 30);
        assert_eq!(apply(&PhotoEditRecipe::default(), &source), source);
    }

    #[test]
    fn turns_and_flips_move_pixels_where_they_should() {
        let source = gradient(4, 3);
        let turned = apply(
            &PhotoEditRecipe {
                rotate: 1,
                ..PhotoEditRecipe::default()
            },
            &source,
        );
        assert_eq!(turned.dimensions(), (3, 4));
        // A quarter turn clockwise puts the bottom-left corner top-left.
        assert_eq!(turned.get_pixel(0, 0), source.get_pixel(0, 2));
        assert_eq!(turned.get_pixel(2, 0), source.get_pixel(0, 0));
        let flipped = apply(
            &PhotoEditRecipe {
                rotate: 2,
                flip_horizontal: true,
                ..PhotoEditRecipe::default()
            },
            &source,
        );
        // A half turn then a mirror left to right is a mirror top to bottom.
        assert_eq!(flipped.get_pixel(1, 0), source.get_pixel(1, 2));
        let cropped = apply(
            &PhotoEditRecipe {
                crop: Some(PhotoCrop {
                    x: 0.5,
                    y: 1.0 / 3.0,
                    width: 0.5,
                    height: 2.0 / 3.0,
                }),
                ..PhotoEditRecipe::default()
            },
            &source,
        );
        assert_eq!(cropped.dimensions(), (2, 2));
        assert_eq!(cropped.get_pixel(0, 0), source.get_pixel(2, 1));
        assert_eq!(cropped.get_pixel(1, 1), source.get_pixel(3, 2));
    }

    #[test]
    fn adjustments_move_tones_the_way_they_say() {
        let grey = RgbImage::from_pixel(8, 8, image::Rgb([128, 128, 128]));
        let with = |adjust: PhotoAdjustments| {
            apply(
                &PhotoEditRecipe {
                    adjustments: adjust,
                    ..PhotoEditRecipe::default()
                },
                &grey,
            )
            .get_pixel(4, 4)
            .0
        };
        let brighter = with(PhotoAdjustments {
            exposure: 0.5,
            ..Default::default()
        });
        assert!(brighter[0] > 160 && brighter[0] == brighter[2]);
        let warmer = with(PhotoAdjustments {
            warmth: 1.0,
            ..Default::default()
        });
        assert!(warmer[0] > 128 && warmer[2] < 128);
        let pink = RgbImage::from_pixel(2, 2, image::Rgb([220, 120, 140]));
        let grey_again = apply(
            &PhotoEditRecipe {
                adjustments: PhotoAdjustments {
                    saturation: -1.0,
                    ..Default::default()
                },
                ..PhotoEditRecipe::default()
            },
            &pink,
        );
        let p = grey_again.get_pixel(0, 0).0;
        assert!(p[0] == p[1] && p[1] == p[2], "{p:?}");
        let vignetted = apply(
            &PhotoEditRecipe {
                adjustments: PhotoAdjustments {
                    vignette: 1.0,
                    ..Default::default()
                },
                ..PhotoEditRecipe::default()
            },
            &RgbImage::from_pixel(64, 48, image::Rgb([200, 200, 200])),
        );
        assert_eq!(vignetted.get_pixel(32, 24).0[0], 200, "the centre stays");
        assert!(vignetted.get_pixel(0, 0).0[0] < 100, "the corners darken");
    }

    /// The recipe the golden picture is made with: a bit of everything.
    fn golden_recipe() -> PhotoEditRecipe {
        PhotoEditRecipe {
            rotate: 1,
            flip_horizontal: true,
            straighten: 7.5,
            crop: Some(PhotoCrop {
                x: 0.12,
                y: 0.1,
                width: 0.7,
                height: 0.75,
            }),
            adjustments: PhotoAdjustments {
                exposure: 0.2,
                contrast: 0.3,
                highlights: -0.4,
                shadows: 0.35,
                saturation: 0.25,
                warmth: 0.3,
                tint: -0.2,
                vignette: 0.5,
            },
            ..PhotoEditRecipe::default()
        }
    }

    /// The golden picture's source: colour that varies on both axes, with
    /// hard edges to show the geometry.
    fn golden_source() -> RgbImage {
        RgbImage::from_fn(96, 64, |x, y| {
            let check = ((x / 8 + y / 8) % 2) as u8 * 40;
            image::Rgb([
                (x * 255 / 95) as u8,
                (y * 255 / 63) as u8,
                180u8.saturating_sub(check),
            ])
        })
    }

    /// The server's render of [`golden_recipe`] is pinned by a PNG, which
    /// the web editor's shader is checked against too. Regenerate it with
    /// `NOFLEX_UPDATE_GOLDEN=1` only when the formulas change on purpose.
    #[test]
    fn renders_the_golden_recipe() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/photo-edit-golden.png");
        let made = apply(&golden_recipe(), &golden_source());
        if std::env::var_os("NOFLEX_UPDATE_GOLDEN").is_some() {
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            made.save(&path).expect("save golden");
            golden_source()
                .save(path.with_file_name("photo-edit-source.png"))
                .expect("save source");
        }
        let golden = image::open(&path).expect("golden").to_rgb8();
        assert_eq!(made.dimensions(), golden.dimensions());
        let worst = made
            .as_raw()
            .iter()
            .zip(golden.as_raw())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or_default();
        // Float rounding may move a value by one between builds; anything
        // more is a change to the math.
        assert!(worst <= 1, "off by {worst}");
    }
}
