// SPDX-License-Identifier: AGPL-3.0-only

//! Making each photo's and video's thumbnail, preview and ThumbHash, and
//! cutting out the parts a multi-frame capture carries.
//!
//! JPEG, PNG and WebP of up to [`still::IN_PROCESS_PIXELS`] are read in
//! process as they're decrypted, as is the JPEG a RAW carries of itself,
//! which is shown in place of its sensor data. Anything else a camera
//! writes (HEIC, AVIF, a RAW without a JPEG, a panorama) goes through
//! ffmpeg, fed the decrypted bytes on its stdin or lent them on the
//! [`Loopback`](super::loopback::Loopback) where it seeks, never a file on
//! disk, and reading them with the demuxer their first bytes call for
//! ([`encode::still_input`]). A JPEG past [`still::MAX_DECODE_PIXELS`] is
//! decoded at a fraction of its size; anything else that large, or past
//! [`still::MAX_DECODE_BYTES`], isn't decoded at all. A video's pictures
//! are a frame of it, read from the loopback listener too.
//!
//! Each picture is kept as AVIF and as JPEG. Thumbnails are always made
//! ahead; previews only where the library and its owner's policy allow,
//! and otherwise when first asked for ([`Pictures::on_demand`]).
//!
//! A locked photo's pictures are sealed under its Locked Folder's key,
//! which is only to hand while its owner has the folder open; until then
//! it waits.

use std::{collections::HashMap, io::Cursor, path::PathBuf, sync::Arc, time::Duration};

use image::{
    DynamicImage, ImageReader, Limits, RgbImage, imageops::FilterType, metadata::Orientation,
};
use noflex_core::{LibraryId, MediaFileId};
use noflex_plugin_host::{
    BackgroundGate, BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle,
    RunGuard, pressure::Resource,
};
use noflex_storage::{
    Derivation, PhotoAsset, PhotoDerivative, PhotoDerivativeKind, PhotoFile, PhotoFileOrigin,
    PhotoFileRole, PhotoImageFormat, PhotoMedia, PhotoPolicy, StorageError,
};

use super::{
    colour, encode,
    files::FileKey,
    ingest::{Ingest, IngestError},
    still::{self, Still},
    video,
};

/// Thumbnails' long edge, for grids at twice their size on dense screens.
pub const THUMB_EDGE: u32 = 640;
/// Previews' long edge, for viewing on a screen.
pub const PREVIEW_EDGE: u32 = 2048;
const THUMB_QUALITY: u8 = 80;
const PREVIEW_QUALITY: u8 = 85;
/// The side the ThumbHash is taken from; it can't use more than 100.
const HASH_EDGE: u32 = 100;
/// The largest picture decoded in process, in pixels a side.
const MAX_SIDE: u32 = 20_000;
const MAX_ALLOC: u64 = 1 << 30;
/// How much of a still's head is read for the XMP listing its parts.
const PARTS_HEAD: usize = 16 << 20;
/// How much of a Top Shot frame is read for its size.
const FRAME_HEAD: usize = 1 << 20;
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(60);
/// Assets taken from the queue at a time.
const BATCH: u32 = 8;

#[derive(Debug, thiserror::Error)]
pub enum DeriveError {
    #[error("{0}")]
    Unreadable(String),
    #[error(transparent)]
    Ingest(#[from] IngestError),
}

impl From<std::io::Error> for DeriveError {
    fn from(error: std::io::Error) -> Self {
        Self::Ingest(error.into())
    }
}

impl From<noflex_storage::StorageError> for DeriveError {
    fn from(error: noflex_storage::StorageError) -> Self {
        Self::Ingest(error.into())
    }
}

fn joined(error: tokio::task::JoinError) -> DeriveError {
    DeriveError::Ingest(std::io::Error::other(error).into())
}

/// Making and keeping the pictures shown for photos and videos.
pub struct Pictures {
    ingest: Arc<Ingest>,
    ffmpeg: PathBuf,
}

impl Pictures {
    /// Pictures made with `ffmpeg` where they can't be in process.
    pub fn new(ingest: Arc<Ingest>, ffmpeg: PathBuf) -> Self {
        Self { ingest, ffmpeg }
    }

    /// `asset` as one upright picture no larger than a preview, the original
    /// when it's a still whose original is kept, and a video's file and what
    /// it was probed as.
    async fn source(&self, asset: &PhotoAsset, key: &FileKey) -> Result<Source, DeriveError> {
        let files = self.ingest.storage().photo_files(asset.work_id).await?;
        let primary = |origin| {
            files
                .iter()
                .find(|f| f.role == PhotoFileRole::Primary && f.origin == origin)
                .cloned()
        };
        let source = primary(PhotoFileOrigin::Upload)
            .or_else(|| primary(PhotoFileOrigin::Optimized))
            .ok_or_else(|| DeriveError::Unreadable("no file to make pictures from".into()))?;
        if asset.media == PhotoMedia::Video {
            let lease = self.ingest.lend(key, &source).await?;
            let probe = video::probe_video(self.ingest.ffprobe(), &lease)
                .await
                .map_err(|e| DeriveError::Unreadable(e.to_string()))?;
            let frame = video::poster_frame(&self.ffmpeg, &lease, probe.shape, PREVIEW_EDGE)
                .await
                .map_err(|e| DeriveError::Unreadable(e.to_string()))?;
            return Ok(Source {
                picture: DynamicImage::ImageRgb8(frame),
                original: None,
                video: Some((source, probe)),
            });
        }
        let still = Still::open(&self.ingest, key, &source).await?;
        let embedded = match noflex_photos::formats::is_raw(&source.mime) {
            true => match still.whole(still::MAX_DECODE_BYTES).await? {
                Some(bytes) => decode_raw_preview(&bytes).await,
                None => None,
            },
            false => None,
        };
        let picture = match embedded {
            Some(picture) => picture,
            None => decode(&self.ffmpeg, &still, stored_size(asset), PREVIEW_EDGE).await?,
        };
        let original = (source.origin == PhotoFileOrigin::Upload).then_some((source, still));
        Ok(Source {
            picture,
            original,
            video: None,
        })
    }

    /// `asset` as one upright picture, decoded from its upload or its
    /// optimized copy as its pictures are made from: for a reader that
    /// needs pixels where no JPEG preview was kept.
    pub(crate) async fn upright(
        &self,
        asset: &PhotoAsset,
        key: &FileKey,
    ) -> Result<DynamicImage, DeriveError> {
        Ok(self.source(asset, key).await?.picture)
    }

    /// Encode `picture` as `format` for `kind`.
    pub(super) async fn encode(
        &self,
        picture: Arc<RgbImage>,
        kind: PhotoDerivativeKind,
        format: PhotoImageFormat,
    ) -> Result<Vec<u8>, DeriveError> {
        match format {
            PhotoImageFormat::Avif => {
                let crf = match kind.base() {
                    PhotoDerivativeKind::Thumb => encode::THUMB_CRF,
                    _ => encode::PREVIEW_CRF,
                };
                encode::picture_avif(&self.ffmpeg, &picture, crf)
                    .await
                    .map_err(|e| DeriveError::Unreadable(format!("encoding AVIF: {e}")))
            }
            PhotoImageFormat::Jpeg => {
                let quality = match kind.base() {
                    PhotoDerivativeKind::Thumb => THUMB_QUALITY,
                    _ => PREVIEW_QUALITY,
                };
                tokio::task::spawn_blocking(move || {
                    noflex_core::jpeg::encode_rgb(
                        picture.as_raw(),
                        picture.width(),
                        picture.height(),
                        quality,
                    )
                    .map_err(|e| DeriveError::Unreadable(format!("encoding JPEG: {e}")))
                })
                .await
                .map_err(joined)?
            }
        }
    }

    /// Encode and seal `picture` as `asset`'s `kind` in `format`.
    async fn keep(
        &self,
        asset: &PhotoAsset,
        key: &FileKey,
        picture: Arc<RgbImage>,
        kind: PhotoDerivativeKind,
        format: PhotoImageFormat,
    ) -> Result<PhotoDerivative, DeriveError> {
        let (width, height) = picture.dimensions();
        let bytes = self.encode(picture, kind, format).await?;
        let (path, file_id) =
            self.ingest
                .derived(asset.library_id, asset.work_id, kind, format, key.writes());
        let size_bytes = bytes.len() as u64;
        self.ingest.store(key, path.clone(), file_id, bytes).await?;
        Ok(PhotoDerivative {
            work_id: asset.work_id,
            kind,
            format,
            path: path.to_string_lossy().into_owned(),
            width,
            height,
            size_bytes,
        })
    }

    /// Make `asset`'s `kind` in `format` now, as it's asked for, and keep it
    /// for next time.
    pub async fn on_demand(
        &self,
        asset: &PhotoAsset,
        key: &FileKey,
        kind: PhotoDerivativeKind,
        format: PhotoImageFormat,
    ) -> Result<PhotoDerivative, DeriveError> {
        let picture = self.source(asset, key).await?.picture;
        let rendered = tokio::task::spawn_blocking(move || render(picture))
            .await
            .map_err(joined)?;
        let picture = match kind.base() {
            PhotoDerivativeKind::Thumb => rendered.thumb,
            _ => rendered.preview,
        };
        let made = self
            .keep(asset, key, Arc::new(picture), kind, format)
            .await?;
        let sealed = key.sealed_under();
        if let Err(error) = self
            .ingest
            .storage()
            .record_photo_derivative(&made, sealed)
            .await
        {
            // Moved across or gone meanwhile: it's sealed under a key the
            // asset left, and its path is its own.
            let _ = tokio::fs::remove_file(&made.path).await;
            return Err(error.into());
        }
        Ok(made)
    }

    /// Cut out and seal the parts the original carries: a motion photo's
    /// clip and Top Shot's frames, each read a range at a time.
    async fn extract(
        &self,
        asset: &PhotoAsset,
        key: &FileKey,
        original: &PhotoFile,
        still: &Still,
    ) -> Result<Vec<PhotoFile>, DeriveError> {
        use noflex_photos::formats::Container;
        if !matches!(still.container, Some(Container::Jpeg | Container::Isobmff)) {
            return Ok(Vec::new());
        }
        let (parts, _) = still
            .read_with(|source| {
                let head = source.read_at(0, PARTS_HEAD).unwrap_or_default();
                noflex_photos::carried_parts(&head, source)
            })
            .await?;
        let clip = parts
            .iter()
            .find(|c| c.kind == noflex_photos::ComponentKind::MotionClip)
            .map(|c| (PhotoFileRole::Motion, c));
        let frames = parts
            .iter()
            .filter(|c| {
                c.kind == noflex_photos::ComponentKind::AlternateFrame && !c.range.is_empty()
            })
            .map(|c| (PhotoFileRole::Frame, c));
        let mut made = Vec::new();
        for (role, part) in clip.into_iter().chain(frames) {
            let length = part.range.end.saturating_sub(part.range.start);
            if part.range.end > still.len {
                continue;
            }
            let id = MediaFileId::new();
            let tag = match role {
                PhotoFileRole::Motion => "motion",
                _ => "frame",
            };
            let mime = part.mime.clone().unwrap_or_else(|| match role {
                PhotoFileRole::Motion => "video/mp4".into(),
                _ => "image/jpeg".into(),
            });
            // Named as what it is, so a plain one opens as itself.
            let name = match noflex_photos::formats::format_of_mime(&mime) {
                Some(format) => format!("{tag}-{id}.{}", format.extension),
                None => format!("{tag}-{id}"),
            };
            let path = self
                .ingest
                .made_path(asset.library_id, asset.work_id, &name, key.writes());
            // Cut out a range at a time: a clip can be hundreds of megabytes.
            let mut reader = still.reader().await?;
            std::io::Seek::seek(&mut reader, std::io::SeekFrom::Start(part.range.start))?;
            self.ingest
                .store_from(
                    key,
                    path.clone(),
                    super::ingest::media_file_id(id),
                    std::io::Read::take(reader, length),
                )
                .await?;
            let size = match role {
                PhotoFileRole::Frame => {
                    let start = part.range.start;
                    still
                        .read_with(move |source| {
                            let head = source
                                .read_at(start, FRAME_HEAD.min(length as usize))
                                .ok()?;
                            ImageReader::new(Cursor::new(head))
                                .with_guessed_format()
                                .ok()
                                .and_then(|r| r.into_dimensions().ok())
                        })
                        .await?
                }
                _ => None,
            };
            made.push(PhotoFile {
                media_file_id: id,
                work_id: asset.work_id,
                role,
                origin: PhotoFileOrigin::Extracted,
                source_id: Some(original.media_file_id),
                mime,
                width: size.map(|s| s.0),
                height: size.map(|s| s.1),
                size_bytes: length,
                path: path.to_string_lossy().into_owned(),
                checksum: None,
                verified: false,
            });
        }
        Ok(made)
    }
}

/// What a photo's or video's pictures are made from.
struct Source {
    /// Upright, no larger than a preview.
    picture: DynamicImage,
    /// A still's original, while it's kept.
    original: Option<(PhotoFile, Still)>,
    /// A video's file, and what it was probed as.
    video: Option<(PhotoFile, video::VideoProbe)>,
}

/// Makes pictures for whatever lacks them, woken by each upload that lands
/// and checking again every ten minutes. While it has work, the optimizer
/// waits ([`busy`](Self::busy)): a fresh upload's thumbnail comes before
/// the backlog of copies.
pub struct Deriver {
    ingest: Arc<Ingest>,
    pictures: Pictures,
    pressure: PressureHandle,
    task: BackgroundTaskHandle,
    events: Option<Arc<noflex_graphql::PhotoEventsBus>>,
    busy: tokio::sync::watch::Sender<bool>,
}

impl Deriver {
    pub fn new(ingest: Arc<Ingest>, ffmpeg: PathBuf) -> Self {
        Self {
            pictures: Pictures::new(ingest.clone(), ffmpeg),
            ingest,
            pressure: PressureHandle::unmonitored(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoPictures),
            events: None,
            busy: tokio::sync::watch::Sender::new(false),
        }
    }

    /// Hold back between photos while the host is under pressure.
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

    /// Whether it has pictures to make now.
    pub fn busy(&self) -> tokio::sync::watch::Receiver<bool> {
        self.busy.subscribe()
    }

    pub fn spawn(self: Arc<Self>) {
        tokio::spawn(async move {
            let mut landed = self.ingest.landed();
            let mut gate = self.pressure.gate(&[Resource::Cpu, Resource::Disk]);
            loop {
                let run = self.task.start();
                let settled = self.run_with(Some((&run, &mut gate))).await;
                drop(run);
                if settled == 0 {
                    self.busy.send_replace(false);
                    let _ = tokio::time::timeout(Duration::from_secs(600), landed.changed()).await;
                }
            }
        });
    }

    /// Work through one batch, returning how many assets it settled.
    pub async fn run_once(&self) -> usize {
        self.run_with(None).await
    }

    async fn run_with(&self, mut gated: Option<(&RunGuard<'_>, &mut BackgroundGate)>) -> usize {
        let storage = self.ingest.storage().clone();
        let mut batches: Vec<(Vec<PhotoAsset>, Option<FileKey>)> = Vec::new();
        match storage.photo_assets_to_derive(BATCH).await {
            Ok(batch) => batches.push((batch, None)),
            Err(error) => tracing::warn!(%error, "photos: listing what needs pictures failed"),
        }
        // A locked photo's pictures are sealed under its folder's key, which
        // is only to hand while its owner has the folder open.
        for library in self.ingest.unlocks().libraries() {
            let Some(key) = self.ingest.unlocks().any_key(library) else {
                continue;
            };
            match storage.locked_photo_assets_to_derive(library, BATCH).await {
                Ok(batch) => batches.push((batch, Some(FileKey::folder(key)))),
                Err(error) => {
                    tracing::warn!(%error, "photos: listing locked photos to picture failed");
                }
            }
        }
        if batches.iter().all(|(batch, _)| batch.is_empty()) {
            return 0;
        }
        self.busy.send_replace(true);
        if let Some((run, _)) = gated.as_ref() {
            run.step(BackgroundStep::PhotoPictures, None);
        }
        let mut previews: HashMap<LibraryId, bool> = HashMap::new();
        let mut settled = 0;
        for (batch, key) in batches {
            for asset in batch {
                if let Some((run, gate)) = gated.as_mut() {
                    run.admit(gate).await;
                }
                let key = match &key {
                    Some(key) => key.clone(),
                    None => match self.ingest.library_key(asset.library_id).await {
                        Ok(key) => key,
                        Err(error) => {
                            tracing::warn!(work = %asset.work_id, %error, "photos: no key for pictures");
                            continue;
                        }
                    },
                };
                let pregenerate = match previews.get(&asset.library_id) {
                    Some(&pregenerate) => pregenerate,
                    None => {
                        let pregenerate = self.pregenerates(asset.library_id).await;
                        previews.insert(asset.library_id, pregenerate);
                        pregenerate
                    }
                };
                let ok = self.settle(&asset, &key, pregenerate).await;
                settled += usize::from(ok);
                if let Some((run, _)) = gated.as_ref() {
                    run.finished(ok);
                }
            }
        }
        settled
    }

    /// Make and record `asset`'s pictures, sealed under `key`, returning
    /// whether it's settled.
    async fn settle(&self, asset: &PhotoAsset, key: &FileKey, pregenerate: bool) -> bool {
        let storage = self.ingest.storage();
        let outcome = match self.derive(asset, key, pregenerate).await {
            Ok(derivation) => derivation,
            Err(DeriveError::Unreadable(why)) => {
                tracing::info!(work = %asset.work_id, %why, "photos: picture couldn't be read");
                Derivation::Unreadable
            }
            Err(DeriveError::Ingest(error)) => {
                tracing::warn!(work = %asset.work_id, %error, "photos: making pictures failed");
                return false;
            }
        };
        let sealed = key.sealed_under();
        match storage
            .record_photo_derivation(asset.work_id, sealed, &outcome)
            .await
        {
            Ok(()) => {
                if let Some(events) = &self.events {
                    events.emit_library(noflex_graphql::PhotoLibraryUpdate {
                        library_id: asset.library_id,
                        kind: noflex_graphql::PhotoLibraryUpdateKind::AssetDerived,
                        work_id: asset.work_id,
                        month: Some(asset.taken_month.clone()),
                    });
                }
                true
            }
            // Moved into or out of the Locked Folder meanwhile, or taken into
            // another asset: what was made is under a key or a work that's
            // gone, and is made again if it's still wanted. Every path it was
            // made at is its own.
            Err(StorageError::Conflict(_) | StorageError::NotFound) => {
                if let Derivation::Made {
                    derivatives,
                    extracted,
                    ..
                } = &outcome
                {
                    let paths = derivatives
                        .iter()
                        .map(|d| &d.path)
                        .chain(extracted.iter().map(|f| &f.path));
                    for path in paths {
                        let _ = tokio::fs::remove_file(path).await;
                    }
                }
                false
            }
            Err(error) => {
                tracing::warn!(work = %asset.work_id, %error, "photos: recording pictures failed");
                false
            }
        }
    }

    /// Whether `library`'s previews are made ahead: the library asks, and
    /// its owner's policy lets it.
    async fn pregenerates(&self, library: LibraryId) -> bool {
        let storage = self.ingest.storage();
        let Ok(Some(photos)) = storage.get_photo_library(library).await else {
            return true;
        };
        let policy = storage
            .get_photo_policy(photos.owner_id)
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| PhotoPolicy::default_for(photos.owner_id));
        photos.pregenerate_previews && policy.allow_pregenerated_previews
    }

    async fn derive(
        &self,
        asset: &PhotoAsset,
        key: &FileKey,
        pregenerate: bool,
    ) -> Result<Derivation, DeriveError> {
        let Source {
            picture,
            original,
            video,
        } = self.pictures.source(asset, key).await?;
        let (width, height) = (picture.width(), picture.height());
        if let Some((file, probe)) = &video {
            // What browsers are asked whether they play it.
            if let Err(error) = self
                .ingest
                .storage()
                .record_photo_file_probe(file.media_file_id, &probe.stored())
                .await
            {
                tracing::warn!(work = %asset.work_id, %error, "photos: keeping a video's probe failed");
            }
        }
        // A video's upload doesn't say its size, nor does a RAW whose
        // header imagesize can't read (CR3, RAF): the video's probe, or the
        // picture shown, does.
        let size = match (&video, asset.media) {
            (Some((_, probe)), _) => Some((probe.shape.width, probe.shape.height)),
            (None, PhotoMedia::Video) => Some((width, height)),
            _ if asset.width.is_none() => Some(
                match noflex_photos::Orientation::new(asset.orientation)
                    .is_some_and(|o| o.swaps_axes())
                {
                    true => (height, width),
                    false => (width, height),
                },
            ),
            _ => None,
        };
        let rendered = tokio::task::spawn_blocking(move || render(picture))
            .await
            .map_err(joined)?;
        let mut wanted = vec![(PhotoDerivativeKind::Thumb, Arc::new(rendered.thumb))];
        if pregenerate {
            wanted.push((PhotoDerivativeKind::Preview, Arc::new(rendered.preview)));
        }
        let mut derivatives = Vec::new();
        for (kind, picture) in wanted {
            for format in [PhotoImageFormat::Jpeg, PhotoImageFormat::Avif] {
                match self
                    .pictures
                    .keep(asset, key, picture.clone(), kind, format)
                    .await
                {
                    Ok(made) => derivatives.push(made),
                    // A JPEG is enough to show; AVIF is made when ffmpeg can.
                    Err(DeriveError::Unreadable(why)) if format == PhotoImageFormat::Avif => {
                        tracing::debug!(work = %asset.work_id, %why, "photos: no AVIF picture");
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        let extracted = match &original {
            Some((file, still)) => self.pictures.extract(asset, key, file, still).await?,
            None => Vec::new(),
        };
        Ok(Derivation::Made {
            thumbhash: rendered.thumbhash,
            derivatives,
            extracted,
            size,
        })
    }
}

/// `asset`'s pixels as stored, if its upload said.
fn stored_size(asset: &PhotoAsset) -> Option<(u32, u32)> {
    asset.width.zip(asset.height)
}

/// `still` upright and in sRGB ([`colour`]), no larger than `edge` a side
/// unless it's decoded in process: there if it can be, else by ffmpeg.
/// `size` is its pixels as stored, where its upload said, which bounds what
/// it costs to decode.
pub(super) async fn decode(
    ffmpeg: &std::path::Path,
    still: &Still,
    size: Option<(u32, u32)>,
    edge: u32,
) -> Result<DynamicImage, DeriveError> {
    let (picture, icc) = decode_as_stored(ffmpeg, still, size, edge).await?;
    let icc = match icc {
        Some(icc) => Some(icc),
        // What ffmpeg decodes, a HEIF's or a large JPEG's, says its profile
        // in a box or segment that's read here.
        None => still
            .read_with(|source| noflex_photos::Embedded::read_from(source).icc)
            .await
            .ok()
            .flatten(),
    };
    Ok(match icc {
        Some(icc) => tokio::task::spawn_blocking(move || colour::to_srgb(picture, &icc))
            .await
            .map_err(joined)?,
        None => picture,
    })
}

/// [`decode`]'s pixels as the still stores them, and the colour profile
/// its decoder read, where it read one.
async fn decode_as_stored(
    ffmpeg: &std::path::Path,
    still: &Still,
    size: Option<(u32, u32)>,
    edge: u32,
) -> Result<(DynamicImage, Option<Vec<u8>>), DeriveError> {
    use noflex_photos::formats::Container;
    let unreadable = |why: &str| DeriveError::Unreadable(why.to_string());
    let mut size = size;
    let pixels = |size: Option<(u32, u32)>| size.map(|(w, h)| u64::from(w) * u64::from(h));
    let _budget = still::admit(still::decode_cost(still.len, pixels(size))).await;
    if matches!(
        still.container,
        Some(Container::Jpeg | Container::Png | Container::Webp)
    ) {
        match decode_in_process(still.reader().await?).await {
            InProcess::Decoded(picture, icc) => return Ok((picture, icc)),
            InProcess::TooLarge(width, height) => size = Some((width, height)),
            InProcess::Unreadable => {}
        }
    }
    if still.len > still::MAX_DECODE_BYTES {
        return Err(unreadable("too large to decode"));
    }
    let lowres = match (still.container, size) {
        (Some(Container::Jpeg), Some(size)) => lowres(size, edge),
        _ => 0,
    };
    let decoded = pixels(size).map(|p| p >> (2 * lowres));
    if decoded.is_some_and(|p| p > still::MAX_DECODE_PIXELS) {
        return Err(unreadable("too many pixels to decode"));
    }
    // A backstop where the upload didn't say its size: the decoder refuses
    // anything larger. It's checked on the size before `-lowres` shrinks
    // it, as well as on the frames it allocates, padded for alignment.
    let ceiling = match (lowres, pixels(size)) {
        (1.., Some(pixels)) => pixels.saturating_mul(2),
        _ => still::MAX_DECODE_PIXELS,
    };
    let mut decoder = vec!["-max_pixels".to_string(), ceiling.to_string()];
    if lowres > 0 {
        decoder.extend(["-lowres".to_string(), lowres.to_string()]);
    }
    let input = still
        .input(&decoder)
        .await
        .map_err(|_| unreadable("not a picture ffmpeg is handed"))?;
    Ok((decode_input(ffmpeg, input, edge).await?, None))
}

/// How many halvings (`-lowres`, at most 3) a JPEG of `size` is decoded
/// at: as many as leave its long side at least `edge`, and enough to bring
/// it within [`still::MAX_DECODE_PIXELS`].
fn lowres((width, height): (u32, u32), edge: u32) -> u32 {
    let long = width.max(height);
    let pixels = u64::from(width) * u64::from(height);
    let keeps_edge = (0..=3).rev().find(|&k| long >> k >= edge).unwrap_or(0);
    let fits = (0..=3)
        .find(|&k| pixels >> (2 * k) <= still::MAX_DECODE_PIXELS)
        .unwrap_or(3);
    keeps_edge.max(fits)
}

/// The JPEG a RAW carries of itself, upright. A camera turns the RAW, not
/// the JPEG inside it, so the RAW's orientation applies unless the JPEG has
/// one of its own.
async fn decode_raw_preview(bytes: &[u8]) -> Option<DynamicImage> {
    let range = noflex_photos::raw_preview(bytes)?;
    let jpeg = bytes
        .get(usize::try_from(range.start).ok()?..usize::try_from(range.end).ok()?)?
        .to_vec();
    let turned = noflex_photos::read_still(bytes).orientation.value();
    let turned = Orientation::from_exif(turned).unwrap_or(Orientation::NoTransforms);
    decode_turned(jpeg, turned).await
}

/// What reading a picture in process came to.
enum InProcess {
    /// Upright, with the colour profile it carries.
    Decoded(DynamicImage, Option<Vec<u8>>),
    /// Past [`still::IN_PROCESS_PIXELS`]: this size as stored.
    TooLarge(u32, u32),
    Unreadable,
}

/// A JPEG, PNG or WebP of up to [`still::IN_PROCESS_PIXELS`] upright, read
/// as it's decrypted.
async fn decode_in_process(reader: super::files::Reader) -> InProcess {
    tokio::task::spawn_blocking(move || {
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_ALLOC);
        let Ok(mut reader) =
            ImageReader::new(std::io::BufReader::new(reader)).with_guessed_format()
        else {
            return InProcess::Unreadable;
        };
        reader.limits(limits);
        let Ok(mut decoder) = reader.into_decoder() else {
            return InProcess::Unreadable;
        };
        let (width, height) = image::ImageDecoder::dimensions(&decoder);
        if u64::from(width) * u64::from(height) > still::IN_PROCESS_PIXELS {
            return InProcess::TooLarge(width, height);
        }
        let orientation =
            image::ImageDecoder::orientation(&mut decoder).unwrap_or(Orientation::NoTransforms);
        let icc = image::ImageDecoder::icc_profile(&mut decoder)
            .ok()
            .flatten();
        match DynamicImage::from_decoder(decoder) {
            Ok(mut picture) => {
                picture.apply_orientation(orientation);
                InProcess::Decoded(picture, icc)
            }
            Err(_) => InProcess::Unreadable,
        }
    })
    .await
    .unwrap_or(InProcess::Unreadable)
}

/// A JPEG, PNG or WebP in memory, turned by `unless_told` where the
/// picture doesn't say how it's turned.
async fn decode_turned(bytes: Vec<u8>, unless_told: Orientation) -> Option<DynamicImage> {
    tokio::task::spawn_blocking(move || {
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_ALLOC);
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        reader.limits(limits);
        let mut decoder = reader.into_decoder().ok()?;
        let orientation = match image::ImageDecoder::orientation(&mut decoder).ok()? {
            Orientation::NoTransforms => unless_told,
            told => told,
        };
        let mut picture = DynamicImage::from_decoder(decoder).ok()?;
        picture.apply_orientation(orientation);
        Some(picture)
    })
    .await
    .ok()
    .flatten()
}

/// Whatever ffmpeg can read of `input`, upright and no larger than `edge`
/// a side, as RGB.
pub(super) async fn decode_input(
    ffmpeg: &std::path::Path,
    input: encode::StillInput,
    edge: u32,
) -> Result<DynamicImage, DeriveError> {
    let unreadable = |why: &str| DeriveError::Unreadable(why.to_string());
    // Shrinks to `edge`, never grows.
    let filter = format!(
        "scale=w='min(iw,{edge})':h='min(ih,{edge})':force_original_aspect_ratio=decrease:flags=lanczos+accurate_rnd+full_chroma_int,format=rgb24"
    );
    let mut output = vec!["-frames:v".to_string(), "1".to_string()];
    output.extend(crate::subprocess::FRAME_TO_STDOUT.map(String::from));
    let stdout = match encode::run_on_still(ffmpeg, input, &filter, &output, FFMPEG_TIMEOUT).await {
        Ok(stdout) if !stdout.is_empty() => stdout,
        Ok(_) => return Err(unreadable("not a picture ffmpeg reads")),
        Err(encode::EncodeError::Failed(stderr)) => {
            tracing::debug!(%stderr, "photos: ffmpeg couldn't read a picture");
            return Err(unreadable("not a picture ffmpeg reads"));
        }
        Err(encode::EncodeError::Timeout) => return Err(unreadable("ffmpeg took too long")),
        Err(_) => return Err(unreadable("ffmpeg failed")),
    };
    image::load_from_memory_with_format(&stdout, image::ImageFormat::Pnm)
        .map_err(|_| unreadable("ffmpeg's frame didn't read"))
}

pub(super) struct Rendered {
    pub(super) thumbhash: Vec<u8>,
    pub(super) thumb: RgbImage,
    pub(super) preview: RgbImage,
}

/// The preview, the thumbnail made from it, and the ThumbHash from that.
pub(super) fn render(picture: DynamicImage) -> Rendered {
    let fit = |picture: &DynamicImage, edge: u32| {
        if picture.width().max(picture.height()) > edge {
            picture.resize(edge, edge, FilterType::Lanczos3)
        } else {
            picture.clone()
        }
    };
    let preview = fit(&picture, PREVIEW_EDGE);
    drop(picture);
    let thumb = fit(&preview, THUMB_EDGE);
    let small = thumb
        .resize(HASH_EDGE, HASH_EDGE, FilterType::Triangle)
        .to_rgba8();
    let thumbhash = thumbhash::rgba_to_thumb_hash(
        small.width() as usize,
        small.height() as usize,
        small.as_raw(),
    );
    Rendered {
        thumbhash,
        thumb: thumb.to_rgb8(),
        preview: preview.to_rgb8(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_preview_a_thumbnail_and_a_hash() {
        let picture = DynamicImage::ImageRgb8(image::RgbImage::from_fn(3000, 2000, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        }));
        let made = render(picture);
        assert!(!made.thumbhash.is_empty() && made.thumbhash.len() < 40);
        assert_eq!(made.thumb.dimensions(), (640, 427));
        assert_eq!(made.preview.dimensions(), (2048, 1365));
    }

    #[test]
    fn leaves_small_pictures_their_size() {
        let picture = DynamicImage::ImageRgb8(image::RgbImage::new(300, 200));
        let made = render(picture);
        assert_eq!(made.thumb.dimensions(), (300, 200));
        assert_eq!(made.preview.dimensions(), (300, 200));
    }
}
